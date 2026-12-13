// ── Check runs (the driver) ─────────────────────────────────────────────
//
// A run's state is `run.json`; what happens next is recomputed from it by the
// backend's `workflow_run_step`, which also launches the passes. This half
// opens the sessions it launched, does the combined apply (its note is
// composed here, like every apply's) and answers the recoveries that need a
// human. It is called after every hand-back, at boot and on every workflow
// refresh, so a run resumes wherever clash stopped. The in-memory sets below
// only stop this process from doubling a call; the run's own states (and the
// backend's per-item lock) are what make a crash recoverable.

const wfDriving = new Set();
const wfApplying = new Set();
// Failed passes whose PR recovery was already offered, so a refresh does not
// ask again: `<item>#<run>#<pass>#<attempt>`.
const wfRunAsked = new Set();

/// The bar's own gates, as the check catalogue reads them.
function wfChecksCtx(item) {
  const prs = itemPrs(item.meta, null, item.prNames);
  const known = prs.filter((p) => p.unanswered != null);
  const planned = wfHasPlanPhase(item) && !!item.hasPlan;
  return {
    status: item.meta.status,
    canReview: wfCanReview(item),
    reviewTarget: wfReviewTarget(item),
    hasPlan: planned,
    canExplainPlan:
      planned && canExplain(item, "explain-plan") && !runningExplainer(item, "explain-plan"),
    canExplainDiff: canExplain(item, "explain-diff") && !runningExplainer(item, "explain-diff"),
    hasPrs: prs.length > 0,
    canSelfReview: wfCanSelfReview(item),
    // Null until some PR's count was fetched: unfetched is not zero.
    unanswered: known.length ? known.reduce((n, p) => n + p.unanswered, 0) : null,
  };
}

/// Explanations describing an older iteration than the item's.
function wfStaleExplanations(item) {
  return staleExplanations(item, (t) => canExplain(item, t));
}

/// Start a check run of `passes` (backend `PassSpec`s). `agent` undefined
/// asks, like every launch; null keeps the item's.
async function wfStartRun(
  item,
  passes,
  { interactive = null, autoApply = false, agent, by = "human", home = ws() } = {}
) {
  if (agent === undefined) {
    agent = await pickWfAgent(item, "review");
    if (agent === null) return null;
  }
  const key = wfKey(item.project, item.slug);
  wfLaunching.add(key);
  const n = passes.length;
  showProgress(`Starting ${n === 1 ? "a check" : `${n} checks`} on ${item.meta.title || item.slug}…`);
  let r = null;
  try {
    r = await invoke("workflow_run_start", {
      project: item.project,
      slug: item.slug,
      passes,
      interactive,
      autoApply,
      agent: agent || null,
      by,
      cols: 120,
      rows: 40,
    });
  } catch (e) {
    if (String(e).includes("already-launching:")) flashToast("Checks for this item are already starting…");
    else uiAlert(`Could not start the checks: ${e}`);
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
  if (r) await wfAfterRunStep(item.project, item.slug, r, home);
  return r;
}

/// Advance the item's run, if it has one.
async function wfDriveRun(project, slug) {
  const key = wfKey(project, slug);
  if (wfDriving.has(key)) return;
  wfDriving.add(key);
  let r = null;
  try {
    r = await invoke("workflow_run_step", { project, slug, cols: 120, rows: 40 });
  } catch (e) {
    console.error("workflow_run_step failed:", e);
  } finally {
    wfDriving.delete(key);
  }
  if (r) await wfAfterRunStep(project, slug, r);
}

/// Every open run, once the current call stack is done: a workflow refresh
/// is the cue, and driving from inside it would refresh inside a refresh.
let wfDrivesQueued = false;
function wfScheduleRunDrives() {
  if (wfDrivesQueued) return;
  wfDrivesQueued = true;
  setTimeout(() => {
    wfDrivesQueued = false;
    for (const it of state.workflows) if (it.run) wfDriveRun(it.project, it.slug);
    wfDispatch();
  }, 0);
}

/// Items an automatic start failed for → when, so a broken one is not
/// retried on every refresh.
const wfAutoFailed = new Map();
const WF_AUTO_RETRY_MS = 5 * 60 * 1000;
/// `<item>:<iteration>:<plan rounds>` of the parked plans already looked at.
const wfAutoSeen = new Set();
let wfDispatching = false;

/// Items autopilot is deciding on or starting something for: they hold
/// their slot, and a second hand-back for one of them is not acted on twice.
const wfAutoBusy = new Set();

/// The parked plans first, then the drafts whose turn has come
/// (`dispatchPicks`: on `auto`, waiting on nothing, within
/// `workflows.auto_limit`). One pass at a time.
async function wfDispatch() {
  if (wfDispatching) return;
  wfDispatching = true;
  try {
    // A plan parked with no hand-back to wake autopilot (its run closed after
    // the round, or clash was closed meanwhile): looked at once per revision,
    // and before any draft, so the slot it is about to use is not given away.
    const parked = state.workflows.filter((it) => {
      if (it.meta.status !== "plan-review" || it.run || driveOf(it, state.wfAssist) !== "auto") return false;
      const key = wfKey(it.project, it.slug);
      if (wfAutoBusy.has(key) || wfLaunching.has(key)) return false;
      const stamp = `${key}:${it.meta.iteration || 0}:${(it.reviewRounds || {}).plan || 0}`;
      if (wfAutoSeen.has(stamp)) return false;
      wfAutoSeen.add(stamp);
      return true;
    });
    for (const it of parked) await wfAutopilot(it.project, it.slug);
    // Each draft is tried once a pass, whatever its launch answered.
    const tried = new Set();
    for (;;) {
      const now = Date.now();
      const skip = new Set([...wfAutoFailed].filter(([, at]) => now - at <= WF_AUTO_RETRY_MS).map(([key]) => key));
      for (const key of tried) skip.add(key);
      // One at a time, from what the list says now: the launch before this
      // one refreshed it, and its item is counted as busy.
      const [it] = dispatchPicks(state.workflows, {
        limit: state.wfAutoLimit || 2,
        assist: state.wfAssist,
        launching: new Set([...wfLaunching, ...wfAutoBusy]),
        skip,
      });
      if (!it) break;
      tried.add(wfKey(it.project, it.slug));
      flashToast(`${it.meta.title || it.slug}: starting on its own`);
      const ok = await wfAutoLaunch(it, "plan");
      if (!ok) wfAutoFailed.set(wfKey(it.project, it.slug), Date.now());
    }
  } finally {
    wfDispatching = false;
  }
}

/// A launch nobody clicked: the item's own agent and workspace, autonomous,
/// a toast where a click would get a dialog, and refused by the backend when
/// the item is no longer at the status the decision was made on.
function wfAutoLaunch(item, phase, waves = null) {
  const root = state.open.get(`view:workflow:${wfKey(item.project, item.slug)}`)?.el || null;
  return launchWfAgent(item, phase, root, null, {
    agent: null,
    interactive: false,
    waves,
    quiet: true,
    expectStatus: item.meta.status,
    home: wfHomeWs(item.project, item.slug),
  });
}

/// Stop, skip, retry or dismiss — `control` is `{ op, pass? }`.
async function wfRunControl(item, batchId, control) {
  const home = ws();
  try {
    const r = await invoke("workflow_run_control", {
      project: item.project,
      slug: item.slug,
      batch: batchId,
      control,
      cols: 120,
      rows: 40,
    });
    await wfAfterRunStep(item.project, item.slug, r, home);
  } catch (e) {
    uiAlert(`The check run could not be updated: ${e}`);
  }
}

/// `home`: where its sessions open — the click's workspace, else the item's.
async function wfAfterRunStep(project, slug, r, home = null) {
  if (!r || r.busy) return;
  home = home || wfHomeWs(project, slug);
  const launched = r.launched || [];
  if (launched.length) {
    await refreshSessions();
    const item = wfItem(project, slug) || { slug, meta: {} };
    for (const l of launched)
      await openSession(l.sessionId, wfSessionName(item, wfRoundJob(l.target, l.publish)), { home });
  }
  if (r.changed || launched.length) {
    await refreshWorkflows();
    wfRebuildItemTab(project, slug);
  }
  await wfRunRecover(project, slug, r.run && r.run.batch);
  if (r.action === "apply" && r.run && r.run.batch) await wfApplyRun(project, slug, r.run.batch);
}

function wfRebuildItemTab(project, slug) {
  const el = state.open.get(`view:workflow:${wfKey(project, slug)}`)?.el;
  if (el) buildWorkflowView(el, project, slug);
}

/// A pass that failed for want of a PR: ask for it and retry, once per
/// attempt. Any other failure is shown in the strip with Retry / Skip.
async function wfRunRecover(project, slug, batch) {
  if (!batch) return;
  for (const [i, p] of batch.passes.entries()) {
    if (p.state !== "failed" || !/^(no-pr|pr-number-unknown):/.test(p.error || "")) continue;
    const ask = `${wfKey(project, slug)}#${batch.id}#${i}#${p.attempts || 0}`;
    if (wfRunAsked.has(ask)) continue;
    wfRunAsked.add(ask);
    const item = wfItem(project, slug);
    if (!item) return;
    // Never a dead end: attach the PR and retry, keep the findings local, or
    // walk away. Only a review that chose to post comments has a local form —
    // a verdict and a reply to a thread *are* the post.
    const local = passIdOf(p) === "review" && p.publish === "pr-comments";
    const how = await uiChoice({
      message: `${passLabel(passIdOf(p), wfChecksCtx(item))} needs a pull request, and this item has none recorded.`,
      detail: local
        ? "Attach the PR to continue as planned, or keep this round's findings local."
        : "Attach the PR to continue — this check exists to talk to it.",
      choices: [
        { label: "Attach PR by URL…", value: "attach", primary: true },
        ...(local ? [{ label: "Run it locally instead", value: "local" }] : []),
      ],
    });
    if (how === "attach") {
      await wfPrRecovery(item, p.error, (fresh) => wfRunControl(fresh, batch.id, { op: "retry", pass: i }));
    } else if (how === "local") {
      await wfRunControl(item, batch.id, { op: "local", pass: i });
    }
  }
}

/// Apply a run's findings as one change round. `human` asks which agent and
/// offers to edit the note first; the pre-authorized path asks nothing.
async function wfApplyRun(project, slug, batch, { human = false } = {}) {
  const home = human ? ws() : wfHomeWs(project, slug);
  const key = wfKey(project, slug);
  if (wfApplying.has(key)) return;
  const item = wfItem(project, slug);
  if (!item || !batch.apply || !(batch.apply.keys || []).length) return;
  wfApplying.add(key);
  let claimed = false;
  try {
    let md = "";
    try {
      md = await invoke("get_workflow_doc", { project, slug, doc: "agent-review.md" });
    } catch (e) {
      console.error("get_workflow_doc(agent-review.md) failed:", e);
    }
    const root = state.open.get(`view:workflow:${key}`)?.el || null;
    const target = item.meta.status === "plan-review" ? "plan" : "diff";
    let agent = batch.agent || null;
    if (human) {
      const n = batch.apply.keys.length;
      const pick = await uiChoice({
        message: `Apply ${n === 1 ? "this check's findings" : `the findings of ${n} checks`}?`,
        detail:
          `They become iteration ${(item.meta.iteration || 0) + 1}'s instructions — one change round, ` +
          `${target === "plan" ? "the plan is versioned first" : "the diff is frozen first"} — and an agent applies them (spends tokens).`,
        choices: [
          { label: "Apply now", value: "go", primary: true },
          { label: "Edit the note first…", value: "edit" },
        ],
      });
      if (!pick) return;
      if (pick === "edit") {
        // The composer records it; stamping the keys closes the run as applied.
        await wfRequestChanges(item, root, target, combinedApplyNote(md, batch.apply.keys), batch.apply.keys);
        return;
      }
      agent = await pickWfAgent(item, changeRoundPhase(item.meta.status));
      if (agent === null) return;
    }
    const keys = await invoke("workflow_run_begin_apply", { project, slug, batch: batch.id });
    claimed = true;
    flashToast(
      `${item.meta.title || slug}: applying ${keys.length === 1 ? "the check's findings" : `${keys.length} checks' findings`} — ${
        target === "plan" ? "revising the plan" : "starting a fix round"
      }`
    );
    await wfRecordAndRevise(item, root, combinedApplyNote(md, keys), agent, keys, home);
  } catch (e) {
    if (claimed) {
      await invoke("workflow_run_abort_apply", { project, slug, batch: batch.id, error: String(e) }).catch(
        () => {}
      );
    }
    uiAlert(`Applying the findings failed: ${e}`);
  } finally {
    wfApplying.delete(key);
  }
  await wfDriveRun(project, slug);
}

// Autopilot's per-item budget, kept in run.json so a restart cannot reset it:
// runs it started since a human last pressed a button on that item. Bounded
// because a reviewer that keeps answering "apply" would otherwise loop
// review → fix → review with nobody watching.
const WF_AUTOPILOT_BUDGET = 3;

/// After an agent hands an item back: advance its run, then — under
/// `workflows.assist = autopilot` — start the recommended checks.
async function wfAfterHandBack(project, slug) {
  await wfDriveRun(project, slug);
  await wfAutopilot(project, slug);
}

/// Start the recommended checks without a click: the ticked ones that post
/// nothing, as a run pre-authorized to apply what its rounds say is worth
/// applying. Approvals, PR flips, change requests and anything posted on
/// GitHub always wait for a person.
async function wfAutopilot(project, slug) {
  const key = wfKey(project, slug);
  if (wfAutoBusy.has(key)) return;
  wfAutoBusy.add(key);
  try {
    await wfAutopilotStep(project, slug);
  } finally {
    wfAutoBusy.delete(key);
  }
}

async function wfAutopilotStep(project, slug) {
  await refreshWorkflows();
  const item = wfItem(project, slug);
  // A run in flight drives itself.
  if (!item || item.run || !runsChecks(item, state.wfAssist)) return;
  const root = state.open.get(`view:workflow:${wfKey(project, slug)}`)?.el || null;
  // The bar decides what is offered; rendering it off-screen reuses every
  // gate instead of restating them here.
  const step = renderWfActions(document.createElement("div"), root, item);
  // On `auto`, a plan its reviews agree on is built without a click.
  const build = autoApproval(item, step, state.wfAssist);
  if (build) {
    flashToast(`${item.meta.title || slug}: the plan passed its review — building it`);
    await wfAutoLaunch(item, "implement", build.waves);
    return;
  }
  if (!step || step.kind !== "check") return;
  const picks = autopilotSelection(recommendedSelection(step, wfStaleExplanations(item)));
  if (!picks.length) return;
  const name = item.meta.title || slug;
  if ((item.autopilotSteps || 0) >= WF_AUTOPILOT_BUDGET) {
    flashToast(`${name}: autopilot paused after ${item.autopilotSteps} runs — your call. Suggested: ${step.reason}`);
    return;
  }
  const ctx = wfChecksCtx(item);
  flashToast(`${name}: autopilot — ${picks.map((p) => passLabel(p.id, ctx).toLowerCase()).join(" + ")}`);
  await wfStartRun(item, picks.map((p) => passSpec(p.id, p.params, ctx)), {
    interactive: false,
    autoApply: true,
    agent: null,
    by: "autopilot",
    // Nobody clicked: the item's own workspace, not whichever is on screen.
    home: wfHomeWs(item.project, item.slug),
  });
}

/// Launch one explanation on its own, alongside whatever the item is doing.
/// Never a check run: an explainer parks nothing and applies nothing, and
/// `explainers.json` already records it, so there is nothing to resume.
async function wfLaunchExplain(item, root, target) {
  const plan = target === "explain-plan";
  // How much of the tree to write up front — the cost knob. The setting's
  // value comes first; every part it leaves closed is a click away later.
  const setting = (await wfAgentSettings()).explainDetail || "critical";
  const detail = await uiListChoice({
    message: "How much should this explanation open up front?",
    items: explainDetailChoices(setting),
  });
  if (detail === null) return;
  // A focus is optional and per-run: "concentrate on the migration step"
  // beats re-reading a document that answered everything but that.
  const focus = await uiPrompt(
    `Spend tokens: an agent reads ${
      plan ? "plan.md and the code it will land in" : "the diff and the surrounding code"
    } and writes two documents — a written explanation with diagrams, and a ` +
      "graphical HTML overview (boxes, arrows, the repos and features it touches). " +
      "It runs alongside whatever else this item is doing — nothing is parked or blocked.\n\n" +
      "Anything specific to concentrate on? (optional)",
    ""
  );
  if (focus === null) return; // cancelled
  await spawnWfExplainer(item, root, target, focus.trim() || null, detail);
}

/// The ▾ menu: every check the stage allows, each launched on its own with
/// its own composer — exactly the standalone round. While a run is in flight
/// only the explanations, which run alongside it.
function wfSoloChecks(item, root, ctx) {
  const launch = {
    review: () => launchWfReview(item, root),
    drift: () => launchWfReview(item, root, { target: "drift" }),
    respond: () => launchWfReviewRespond(item, root),
    "explain-plan": () => wfLaunchExplain(item, root, "explain-plan"),
    "explain-diff": () => wfLaunchExplain(item, root, "explain-diff"),
  };
  const explains = (id) => id === "explain-plan" || id === "explain-diff";
  const again = { "explain-plan": item.planExplain, "explain-diff": item.diffExplain };
  return listedPasses(ctx)
    .filter((id) => !item.run || explains(id))
    .map((id) => ({
      label: `${passLabel(id, ctx)}${explains(id) && wfExplainAny(again[id]) ? " again" : ""}…`,
      hint: passBadge(id),
      action: launch[id],
    }));
}

/// The PRs a pass reads by default — the same rule the scope dialog
/// pre-ticks, so a run started from a chip promises what the dialog would.
function wfDefaultPrUrls(item, action) {
  const model = prScopeModel(itemPrs(item.meta, item.prStack, item.prNames), action);
  if (!model.candidates.length) return [];
  return model.needed ? model.rows.filter((r) => r.checked).map((r) => r.url) : model.only.urls;
}

/// The checklist: every check the stage allows, the recommended ones ticked
/// (never one that posts), each with its own options. Any subset runs as one
/// check run; "only this" runs one row on its own.
async function wfComposeChecks(item, { preselect = null } = {}) {
  const ctx = wfChecksCtx(item);
  // The recommender reads every pass the stage allows; the rows are the
  // listed ones, a verdict riding on the code review's row.
  const ids = listedPasses(ctx).filter(() => ctx.canReview);
  if (!ids.length) return;
  const detailDefault = (await wfAgentSettings()).explainDetail || "critical";
  const step = wfNextStep(item, {
    available: new Set(),
    passes: new Set(availablePasses(ctx)),
    pending: pendingReviewRound(item),
    prs: itemPrs(item.meta, null, item.prNames),
    hasPlan: ctx.hasPlan,
    agentStatus: wfAgentStatus(item),
    limit: wfAgentLimit(item),
  });
  // A recommended verdict is the code review row with "post a verdict"
  // picked — never ticked for you, since it posts.
  const rec = recommendedSelection(step, wfStaleExplanations(item)).map((r) =>
    r.id === "self-review"
      ? { ...r, id: "review", params: { ...r.params, publish: "verdict", depth: r.params.depth || "deep" } }
      : r
  );
  const ticked = new Set((preselect || rec.filter((r) => r.ticked).map((r) => r.id)).map(listedPassOf));
  const reasons = Object.fromEntries(rec.map((r) => [r.id, r.reason]));
  const recParams = Object.fromEntries(rec.map((r) => [r.id, r.params || {}]));
  if (preselect && preselect.includes("self-review"))
    recParams.review = { ...(recParams.review || {}), publish: "verdict" };

  const picked = await new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review wf-checks";
    const msg = document.createElement("p");
    msg.textContent = `Check “${item.meta.title || item.slug}”`;
    const intro = document.createElement("p");
    intro.className = "dialog-detail";
    intro.textContent =
      "Ticked checks run as one check run over this iteration: explanations alongside, the rest one after another over the same code. " +
      "Their findings become one change round. A restart resumes the run where it stopped.";
    box.append(msg, intro);
    const body = document.createElement("div");
    body.className = "wf-review-body";
    box.appendChild(body);

    const rows = [];
    const mkSelect = (options, value) => {
      const sel = document.createElement("select");
      for (const [v, label] of options) {
        const o = document.createElement("option");
        o.value = v;
        o.textContent = label;
        sel.appendChild(o);
      }
      sel.value = value;
      return sel;
    };
    for (const id of ids) {
      const row = document.createElement("div");
      row.className = "wf-check-row";
      const head = document.createElement("label");
      head.className = "wf-review-opt";
      const box2 = document.createElement("input");
      box2.type = "checkbox";
      box2.checked = ticked.has(id);
      const text = document.createElement("span");
      text.className = "wf-review-opt-text";
      const label = document.createElement("span");
      label.className = "wf-review-opt-label";
      label.textContent = passLabel(id, ctx);
      const badge = document.createElement("span");
      badge.className = "wf-check-badge";
      badge.textContent = passBadge(id);
      label.appendChild(badge);
      const detail = document.createElement("span");
      detail.className = "wf-review-opt-detail";
      const prs = itemPrs(item.meta, null, item.prNames);
      detail.textContent = reasons[id]
        ? `Suggested — ${reasons[id]}`
        : id === "respond"
          ? answerCommentsTitle(ctx.unanswered, prs.length > 1 ? `${prs.length} PRs` : "the PR")
          : passDetail(id, ctx);
      text.append(label, detail);
      head.append(box2, text);
      const only = document.createElement("button");
      only.className = "wf-check-only";
      only.textContent = "Run only this →";
      head.appendChild(only);
      row.appendChild(head);

      const opts = document.createElement("div");
      opts.className = "wf-check-opts";
      const read = {};
      if (id === "review") {
        const depth = mkSelect(
          [
            ["standard", "Standard — one pass, every finding verified"],
            ["deep", "Deep — pass after pass until one finds nothing new"],
          ],
          recParams.review && recParams.review.depth === "deep" ? "deep" : "standard"
        );
        opts.appendChild(depth);
        read.depth = () => depth.value;
        if (wfHasPr(item) && ctx.reviewTarget === "diff") {
          const publish = mkSelect(
            [
              ["local", "Findings stay here"],
              ["pr-comments", "Also post them on the PR"],
              ...(ctx.canSelfReview ? [["verdict", "Post a verdict on the PR — approve or request changes"]] : []),
            ],
            recParams.review && recParams.review.publish === "verdict" && ctx.canSelfReview
              ? "verdict"
              : "local"
          );
          opts.appendChild(publish);
          read.publish = () => publish.value;
          // Which PRs a verdict is posted on — the scope rule's answer, shown
          // and changeable only while the row ends in a verdict.
          let urls = wfDefaultPrUrls(item, "selfReview");
          const line = document.createElement("span");
          line.className = "wf-check-scope";
          const change = document.createElement("button");
          change.textContent = "Change…";
          change.onclick = async () => {
            const sel = await pickPrScope(item, "selfReview", { selected: urls });
            if (sel && sel.urls.length) {
              urls = sel.urls;
              show();
            }
          };
          const show = () => {
            const on = publish.value === "verdict";
            line.hidden = !on;
            change.hidden = !on || itemPrs(item.meta, null, item.prNames).length < 2;
            line.textContent = `PRs: ${prScopeSummary({ urls, all: false }, itemPrs(item.meta, null, item.prNames))}`;
          };
          publish.addEventListener("change", show);
          show();
          opts.append(line, change);
          read.prUrls = () => (publish.value === "verdict" ? urls : []);
        }
      } else if (id === "explain-plan" || id === "explain-diff") {
        const detail = mkSelect(
          explainDetailChoices(detailDefault).map((c) => [c.value, `${c.label} — ${c.detail}`]),
          detailDefault
        );
        opts.appendChild(detail);
        read.detail = () => detail.value;
        const focus = document.createElement("input");
        focus.type = "text";
        focus.placeholder = "Anything to concentrate on? (optional)";
        opts.appendChild(focus);
        read.focus = () => focus.value;
      } else if (id === "respond") {
        const action = "respond";
        let urls = wfDefaultPrUrls(item, action);
        const line = document.createElement("span");
        line.className = "wf-check-scope";
        const show = () => (line.textContent = `PRs: ${prScopeSummary({ urls, all: false }, itemPrs(item.meta, null, item.prNames))}`);
        show();
        opts.appendChild(line);
        if (itemPrs(item.meta, null, item.prNames).length > 1) {
          const change = document.createElement("button");
          change.textContent = "Change…";
          change.onclick = async () => {
            const sel = await pickPrScope(item, action, { selected: urls });
            if (sel && sel.urls.length) {
              urls = sel.urls;
              show();
            }
          };
          opts.appendChild(change);
        }
        read.prUrls = () => urls;
      }
      if (opts.childNodes.length) row.appendChild(opts);
      const sync = () => {
        opts.hidden = !box2.checked;
        row.classList.toggle("on", box2.checked);
      };
      box2.addEventListener("change", () => {
        sync();
        syncRun();
      });
      sync();
      body.appendChild(row);
      const spec = () =>
        passSpec(
          id,
          Object.fromEntries(Object.entries(read).map(([k, f]) => [k, f()])),
          ctx
        );
      rows.push({ id, box: box2, spec });
      only.onclick = (e) => {
        e.preventDefault();
        submit([rows.find((r) => r.id === id)]);
      };
    }

    const agentGroup = wfAgentGroup(item);
    body.appendChild(agentGroup.fs);
    const how = document.createElement("label");
    how.className = "wf-check-shared";
    how.textContent = "How the rounds run ";
    const interaction = mkSelect(
      [
        ["ask", "Ask in each session"],
        ["interactive", "Interactive — triage with me"],
        ["autonomous", "Autonomous"],
      ],
      ["interactive", "autonomous"].includes(item.meta.interactionDefault)
        ? item.meta.interactionDefault
        : "ask"
    );
    how.appendChild(interaction);
    body.appendChild(how);
    const applyRow = document.createElement("label");
    applyRow.className = "wf-review-opt wf-review-apply";
    const applyBox = document.createElement("input");
    applyBox.type = "checkbox";
    applyBox.checked = !!(item.meta.review && item.meta.review.autoApply);
    const applyText = document.createElement("span");
    applyText.className = "wf-review-opt-text";
    const applyLabel = document.createElement("span");
    applyLabel.className = "wf-review-opt-label";
    applyLabel.textContent = "Apply the findings when the run finishes";
    const applyDetail = document.createElement("span");
    applyDetail.className = "wf-review-opt-detail";
    applyDetail.textContent =
      "One change round for every round that says its findings are worth applying. Rounds that say nothing or no wait for you.";
    applyText.append(applyLabel, applyDetail);
    applyRow.append(applyBox, applyText);
    body.appendChild(applyRow);

    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const submit = (chosen) => {
      if (!chosen.length) return;
      done({
        passes: chosen.map((r) => r.spec()),
        interactive: interactiveParam(interaction.value),
        autoApply: applyBox.checked,
        agent: agentGroup.value(),
      });
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    const run = document.createElement("button");
    run.className = "primary";
    const syncRun = () => {
      const n = rows.filter((r) => r.box.checked).length;
      run.disabled = n === 0;
      run.textContent = n === 1 ? "Run 1 check" : `Run ${n} checks`;
    };
    syncRun();
    run.onclick = () => submit(rows.filter((r) => r.box.checked));
    actions.append(cancel, run);
    box.appendChild(actions);
    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => run.focus(), 0);
  });
  if (!picked) return;
  await wfStartRun(item, picked.passes, {
    interactive: picked.interactive,
    autoApply: picked.autoApply,
    agent: picked.agent,
  });
}
