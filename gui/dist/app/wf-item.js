// Per-tab UI state (active sub-view, viewed iteration) — survives rebuilds
// triggered by `workflows-changed` so a refresh never yanks you elsewhere.
const wfTabState = new Map(); // "project/slug" -> { subView, iteration }

/// Item detail view: header strip + sub-view bar + content + action bar.
async function buildWorkflowView(el, project, slug) {
  const key = wfKey(project, slug);
  const ts = wfTabState.get(key) || { subView: null, iteration: null };
  wfTabState.set(key, ts);
  el.classList.add("wf-view");
  el.innerHTML = loaderMarkup("Opening the item…");

  let item = wfItem(project, slug);
  if (!item) {
    try {
      state.workflows = await invoke("list_workflow_items");
    } catch (e) {
      console.error("list_workflow_items failed:", e);
    }
    item = wfItem(project, slug);
  }
  if (!item) {
    el.innerHTML = "<h4>WORKFLOW</h4><p class='hint'>item not found (deleted?)</p>";
    return;
  }

  // Jev's advice, when it has something new to read (cached otherwise).
  wfJevAdvise(project, slug);

  // Opening a PR-bearing parked item refreshes its recorded PR state right
  // away (number, draft/merged state, unanswered-comment count) instead of
  // waiting for the next 60s poll tick — an agent-created PR is URL-only
  // until a refresh fills it. Fire-and-forget: the backend throttles to one
  // gh call per 30s per item and only writes meta on change, so this can
  // never loop the FS watcher.
  {
    const st = item.meta.status;
    if (
      (st === "pr-draft" || st === "pr-ready" || st === "diff-review") &&
      itemPrs(item.meta, null, item.prNames).length
    ) {
      invoke("refresh_workflow_pr", { project, slug, force: false }).catch(() => {});
    }
  }

  // Landing sub-view depends on the mode: a review-only item has no plan, so
  // the diff is what it is about. Resolved here (not at tab-state creation)
  // because the mode is only known once the item is loaded. A restored tab can
  // also carry a "plan" sub-view the item no longer offers — coerce it, or the
  // view would render a doc with no tab to leave it by.
  // A project in waves opens on its roadmap: where it stands and what is
  // next is the first question about one.
  const hasWaves = !!(waveSummary(item) || wavesIssue(item));
  if (!ts.subView && hasWaves) ts.subView = "waves";
  if (!ts.subView || (ts.subView === "plan" && !wfHasPlanPhase(item)))
    ts.subView = wfHasPlanPhase(item) ? "plan" : "diff";
  if (ts.subView === "waves" && !hasWaves) ts.subView = wfHasPlanPhase(item) ? "plan" : "diff";
  if (ts.subView === "prs" && itemPrs(item.meta, null, item.prNames).length < 2) ts.subView = "diff";
  // Same coercion for the agent-reviews tab, which only exists once a round has
  // run: a tab restored from a state where it did would otherwise render a doc
  // with no tab to leave it by.
  if (ts.subView === "agentReview" && !(item.hasAgentReview || item.meta.reviewRound))
    ts.subView = "diff";
  if (ts.subView === "handoff" && !item.handoff) ts.subView = "diff";
  // And for Structure, which only exists once an explain round wrote it.
  // Tab names from a persisted layout written before the pairs existed.
  if (ts.subView === "structure" || ts.subView === "explain") ts.subView = "explainDiff";
  if (ts.subView === "blueprint") ts.subView = "explainPlan";
  if (ts.subView === "explainDiff" && !wfExplainAny(item.diffExplain)) ts.subView = "diff";
  if (ts.subView === "explainPlan" && !wfExplainAny(item.planExplain)) ts.subView = "diff";
  // Same for the drift report, which only exists once a comparison round ran.
  if (ts.subView === "drift" && !wfExplainAny(item.driftReport)) ts.subView = "diff";
  // An item with no plan phase has no plan history either.
  if (ts.subView === "revisions" && !wfHasPlanPhase(item)) ts.subView = "diff";
  // The plan drill-downs are now versions of the Plan tab; a tab persisted
  // before that lands there instead of falling through to the diff.
  if (ts.subView === "planAt" || ts.subView === "planDiff") {
    ts.planVersion = ts.subView === "planAt" ? ts.iteration : null;
    ts.planCompare = ts.subView === "planDiff";
    ts.planBase = ts.subView === "planDiff" ? ts.iteration : null;
    ts.subView = wfHasPlanPhase(item) ? "revisions" : "diff";
  }

  el.innerHTML = "";
  const info = wfStatusInfo(item.meta.status);

  // The explanation the agent draws is read at a glance, so its ⤢ hands it
  // the whole tab: everything but the sub-view bar (the way back) steps
  // aside. Gated on the drawing actually existing — a stale `explainBig`
  // from another item would otherwise hide the chrome with no ⤢ to undo it,
  // since the written form has no zoom of its own.
  const explainWhich =
    ts.subView === "explainPlan"
      ? "plan"
      : ts.subView === "explainDiff"
        ? "diff"
        : ts.subView === "drift"
          ? "drift"
          : null;
  const explainForms = explainWhich ? wfExplainFormsFor(item, explainWhich) : null;
  const bigDrawing = !!(
    ts.explainBig &&
    explainForms &&
    explainForms.html &&
    ts.explainView !== "text"
  );

  // ── Header strip ──
  const head = document.createElement("div");
  head.className = "wf-head";
  const warn =
    item.agentAlive === false
      ? ` · <span class="wf-warn">⚠ agent gone</span>`
      : "";
  // Non-default entry modes get their own chip: it explains why the pipeline
  // is shorter than the canonical one (no plan, or a supplied plan).
  const modeChip = wfIsReviewOnly(item)
    ? `<span class="wf-chip wf-mode" title="Review-only item — no planning or first implementation phase">⌕ REVIEW ONLY</span>`
    : item.meta.mode === "from-plan"
      ? `<span class="wf-chip wf-mode" title="The plan was supplied, not written by an agent">◫ FROM PLAN</span>`
      : "";
  const branchBit = item.meta.branch ? ` · ${escapeHtml(item.meta.branch)}` : "";
  head.innerHTML =
    `<span class="wf-title" title="Double-click to rename">${escapeHtml(item.meta.title || item.slug)}</span>` +
    `<span class="wf-chip ${info.cls}">${info.icon} ${info.label}</span>` +
    modeChip +
    `<span class="wf-meta">${escapeHtml(item.project)}${branchBit} · it.${
      item.meta.iteration || 1
    }${warn}</span>` +
    (item.meta.proposedBy
      ? `<span class="wf-chip" title="A keeper proposed this item; nothing ran until you started it">◉ proposed by ${escapeHtml(
          item.meta.proposedBy.replace(/^keeper:/, "")
        )}</span>`
      : "") +
    `<span class="spacer"></span>`;
  head.querySelector(".wf-title").ondblclick = () => renameWorkflowItem(item);
  // One button per PR: the primary (numbers only — its repo is the item's),
  // then each linked PR named by repo. Right-clicking ANY of them opens that
  // PR's own action menu — on a multi-repo item the per-repo decisions have
  // to live somewhere, and the PR itself is the only surface that identifies
  // which repository they are about.
  // A stacked item lists its PRs base → tip, each with its layer. Past a
  // handful the row stops being readable — ten chips with ten states — so a
  // bigger item shows its primary and one summary that opens the Pull
  // requests tab, where every PR has a row of its own.
  const headPrs = itemPrs(item.meta, item.prStack, item.prNames);
  const manyPrs = headPrs.length > WF_HEAD_PR_LIMIT;
  if (manyPrs) {
    const sum = document.createElement("button");
    sum.className = "icon-btn wide wf-itemprs-summary wf-head-ctx";
    const counts = prCounts(headPrs);
    const errs = Object.keys(item.prErrors || {}).length;
    sum.innerHTML = `${svgIcon("pr", 12)}<span>${escapeHtml(prCountsText(counts))}${
      errs ? ` <span class="wf-warn">· ${errs} not refreshed</span>` : ""
    }</span>`;
    sum.title = `Every PR of this item, by ${item.waves ? "wave" : "repository"} — ${checkedAgo(item.prCheckedAt)}`;
    sum.onclick = () => {
      ts.subView = "prs";
      buildWorkflowView(el, item.project, item.slug);
    };
    head.appendChild(sum);
  }
  for (const pr of manyPrs ? headPrs.filter((p) => p.primary) : headPrs) {
    const prBtn = document.createElement("button");
    prBtn.className = "icon-btn wide wf-head-ctx" + (pr.primary ? "" : " wf-linked-pr");
    const label = pr.primary ? `#${pr.number || "PR"}` : prChipLabel(pr);
    const stateBit = prStateLabel(pr);
    prBtn.innerHTML = `${svgIcon("pr", 12)}<span>${escapeHtml(label)}${
      stateBit && stateBit !== "open" ? ` ${escapeHtml(stateBit)}` : ""
    }${pr.stack ? ` <span class="dim">${prStackLabel(pr)}</span>` : ""}</span>`;
    const healthEl = wfPrHealthEl(pr);
    if (healthEl) prBtn.appendChild(healthEl);
    const health = prHealthTitle(pr);
    prBtn.title =
      `${pr.url} — ${pr.primary ? "primary PR" : "linked PR"}${wfPrStackHint(pr)}` +
      (health ? ` · ${health}` : "") +
      "; right-click for this PR's own actions";
    prBtn.onclick = () => openLink(pr.url);
    prBtn.oncontextmenu = (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      showContextMenu(ev.clientX, ev.clientY, wfPrMenu(item, pr, el));
    };
    head.appendChild(prBtn);
  }
  if (item.prStackIssue) head.appendChild(wfStackIssueChip(item.prStackIssue));
  // A project in waves says where it stands from the header, one click from
  // its board.
  // An empty board has no summary: it shows no chip rather than a crash.
  const headWaves = waveSummary(item);
  if (headWaves || wavesIssue(item)) {
    const chip = document.createElement("button");
    chip.className = "icon-btn wide wf-waves-chip wf-head-ctx";
    chip.textContent = wavesIssue(item) ? "Waves ⚠" : headWaves.text;
    chip.title = wavesIssue(item)
      ? `waves.json can't be used: ${wavesIssue(item)}`
      : "Open the waves board";
    chip.onclick = () => {
      ts.subView = "waves";
      buildWorkflowView(el, item.project, item.slug);
    };
    head.appendChild(chip);
  }
  {
    const tourBtn = document.createElement("button");
    tourBtn.className = "icon-btn wf-tour-btn";
    tourBtn.textContent = "?";
    tourBtn.title = "A tour of this view";
    tourBtn.onclick = () => startItemTour(el);
    head.appendChild(tourBtn);
  }
  if (!bigDrawing) el.appendChild(head);

  // ── Pipeline stepper ──
  // "Where am I, what happened, what's left" at a glance: the mode's main
  // line with done/current/future states, the loop counters as chips.
  if (!bigDrawing) {
    const model = wfPipelineModel({
      status: item.meta.status,
      mode: item.meta.mode || "full",
      reviewRound: item.meta.reviewRound || 0,
      iteration: item.meta.iteration || 1,
      prDraft: item.meta.pr && item.meta.pr.url ? !!item.meta.pr.draft : null,
      reviewReturnStatus: item.meta.review ? item.meta.review.returnStatus : null,
      reviewRoundInFlight:
        item.meta.status === "reviewing" && item.meta.review ? item.meta.review.round : 0,
    });
    const strip = document.createElement("div");
    strip.className = "wf-pipeline" + (model.dead ? " dead" : "");
    // A stage you have already passed is clickable: the stepper is where you
    // look to ask "where am I", so it is where you reach when the answer is
    // "further along than I should be". Only the parked stages behind the item
    // qualify — see wfRewindTargets.
    const back = wfMoveTargets(item);
    model.nodes.forEach((n, i) => {
      if (i) {
        const sep = document.createElement("span");
        sep.className = "wf-pipe-sep" + (n.state === "future" ? " future" : "");
        strip.appendChild(sep);
      }
      const to = n.state === "done" ? wfNodeRewindStatus(n.id, back) : null;
      const node = document.createElement("span");
      node.className = `wf-pipe-node ${n.state}${to ? " back" : ""}`;
      // A narrow stepper shows only the dots; the label stays a hover away.
      node.title = n.label + (n.sub ? ` — ${n.sub}` : "");
      node.innerHTML =
        `<span class="wf-pipe-dot">${n.state === "done" ? "✓" : ""}</span>` +
        `<span class="wf-pipe-label">${escapeHtml(n.label)}</span>` +
        (n.sub ? `<span class="wf-pipe-sub">${escapeHtml(n.sub)}</span>` : "");
      if (to) {
        node.title = `Move this item back to ${wfStatusInfo(to).label} — ${wfStageBlurb(to)}. Nothing is deleted; no agent, no tokens.`;
        node.onclick = () => wfMoveBack(item, el, to);
      }
      strip.appendChild(node);
    });
    if (model.chips.length) {
      const sp = document.createElement("span");
      sp.className = "spacer";
      strip.appendChild(sp);
      for (const c of model.chips) {
        const chip = document.createElement("span");
        chip.className = "wf-pipe-chip";
        chip.textContent = c;
        strip.appendChild(chip);
      }
    }
    el.appendChild(strip);
  }

  // ── Sub-view bar ──
  const bar = document.createElement("div");
  bar.className = "wf-subbar";
  // Review-only items have no plan at all — an always-empty Plan tab would
  // read as a missing step rather than an absent phase.
  const subViews = [
    ...(wfHasPlanPhase(item)
      ? [
          ["plan", `Plan${item.hasPlan ? "" : " ·empty"}`],
          // Its own tab rather than a switcher inside Plan: reading the plan
          // and studying how it got here are different jobs, and the reading
          // one must always open on the current text.
          ["revisions", "◫ Revisions"],
        ]
      : []),
    // A project planned as waves: the schedule, what is approved, what runs
    // next and what may run alongside it.
    ...(waveSummary(item) || wavesIssue(item)
      ? [["waves", wavesIssue(item) ? "Waves ⚠" : waveSummary(item).text.split(" · ")[0]]]
      : []),
    // Several PRs get a list of their own: state, threads, stack, wave and
    // whether the last refresh reached them.
    ...(itemPrs(item.meta, null, item.prNames).length > 1
      ? [["prs", `Pull requests (${itemPrs(item.meta, null, item.prNames).length})`]]
      : []),
    // "Review" and "Agent reviews" side by side told you nothing about which
    // was which. One holds your notes, the other the reviewer's findings.
    ["review", `Change requests${item.hasReview ? "" : " ·empty"}`],
    // The executor's note at the end of its last phase: what it did, what it
    // is unsure about, what it ran, and what it suggests next.
    ...(item.handoff ? [["handoff", "↩ Hand-off"]] : []),
    // The hand-offs' questions, kept across rounds with your answers.
    ...((item.decisions || []).length ? [["decisions", decisionsTabLabel(item)]] : []),
    // Agent review rounds accumulate, so the tab counts them — that count is
    // the item's review history and the reason a round is worth repeating.
    ...(item.hasAgentReview || item.meta.reviewRound
      ? [["agentReview", `Agent reviews${item.meta.reviewRound ? ` (${item.meta.reviewRound})` : ""}`]]
      : []),
    // Two artifacts, explained separately: what the work is *going* to do and
    // what it *did* are different documents, and a round on one must never
    // overwrite the other. Each tab holds both forms of its explanation — the
    // diagram page and the prose — behind one toggle.
    ...(wfExplainAny(item.planExplain) ? [["explainPlan", "◫ Plan explained"]] : []),
    ...(wfExplainAny(item.diffExplain) ? [["explainDiff", "◫ Changes explained"]] : []),
    // The comparison between those two. Its own tab because it is a third
    // document with a third question — and unlike them it carries a verdict,
    // so it must not read as a variant of either.
    ...(wfExplainAny(item.driftReport) ? [["drift", "⇄ Plan vs changes"]] : []),
    ["diff", item.openAnnotations > 0 ? `Diff 💬${item.openAnnotations}` : "Diff"],
    // The timeline counts everything it feeds on: change rounds + review rounds.
    [
      "history",
      (() => {
        const n = item.historyIterations.length + (item.meta.reviewRound || 0);
        return `Timeline${n ? ` (${n})` : ""}`;
      })(),
    ],
    // Per-item configuration — right-aligned, meta rather than content.
    [
      "settings",
      (() => {
        const n = WfOutline.itemOverrides(item.meta).length;
        return `⚙ Settings${n ? ` (${n})` : ""}`;
      })(),
    ],
  ];
  const selectSubView = (id) => {
    ts.subView = id;
    if (id !== "diff") ts.iteration = null;
    // Clicking either plan tab means "show me the plan", not "show me the
    // comparison I was looking at ten minutes ago".
    if (id === "plan" || id === "revisions") {
      ts.planVersion = null;
      ts.planCompare = false;
      ts.planBase = null;
    }
    buildWorkflowView(el, project, slug);
  };
  // Two item views over the same sub-view list (Settings → Appearance →
  // Workflow item view): Tabs, the row above; Workbench, a grouped outline
  // beside a main column that opens on the next step. A full-screen drawing
  // keeps the bare tab row either way.
  const bench = !bigDrawing && WfOutline.itemViewOf(state.settings.workflowView).id === "workbench";
  el.classList.toggle("wf-bench-view", bench);
  let host = el;
  // Workbench: the outline, the content under its next-step card, and — when
  // the tab is wide — a context rail with the item's waves, PRs and agents
  // (a container query on the tab, so a split pane gets no rail; the header
  // carries the same facts there). See wf-rail.js.
  let rail = null;
  if (bench) {
    const wrap = document.createElement("div");
    wrap.className = "wf-bench";
    const main = document.createElement("div");
    main.className = "wf-bench-main";
    rail = document.createElement("aside");
    rail.className = "wf-rail";
    wrap.append(wfRenderOutline(subViews, ts.subView, selectSubView), rail, main);
    el.appendChild(wrap);
    host = main;
  } else {
    for (const [id, label] of subViews) {
      const b = document.createElement("button");
      const active = ts.subView === id;
      b.className = "wf-subtab" + (active ? " active" : "") + (id === "settings" ? " wf-subtab-end" : "");
      b.textContent = label;
      b.onclick = () => selectSubView(id);
      bar.appendChild(b);
    }
    el.appendChild(bar);
  }

  // ── Last review round outcome ──
  // The verdict and what (if anything) was published, without opening the
  // report. Hidden while a round is in flight — the action bar owns that —
  // and on the explanation tabs, where a review's verdict is a line of text
  // above a document that has nothing to do with it (the Agent reviews tab
  // is one click away).
  if (item.lastAgentReview && item.meta.status !== "reviewing" && !explainWhich) {
    const r = item.lastAgentReview;
    const strip = document.createElement("div");
    strip.className = "wf-review-strip";
    const posted = (r.published || []).length
      ? `Published: ${r.published.join(" · ")}`
      : "Nothing published — findings are local to this item";
    // Whether anything has been done with it yet is the state the strip was
    // missing: a round that reads as finished but was never applied is exactly
    // the case where the review looks like it evaporated. Silent for a round
    // that was never applyable (an explainer, or a round about the artifact of
    // another stage) — see reviewAppliedState.
    const applied = reviewAppliedState(item);
    if (applied === "pending") strip.classList.add("pending");
    const flag =
      applied === "pending"
        ? r.apply === false
          ? ' <span class="wf-review-strip-flag done">nothing to apply</span>'
          : ' <span class="wf-review-strip-flag">not applied yet</span>'
        : applied === "applied"
          ? ' <span class="wf-review-strip-flag done">applied</span>'
          : "";
    strip.innerHTML =
      `<span class="wf-review-strip-round">⌕ ${escapeHtml(roundLabel(r))}${
        r.heading ? ` · ${escapeHtml(r.heading)}` : ""
      }${flag}</span>` +
      `<span class="wf-review-strip-verdict">${escapeHtml(wfShort(r.verdict, 180))}</span>` +
      `<span class="wf-review-strip-published">${escapeHtml(wfShort(posted, 140))}</span>`;
    const says =
      r.apply === true
        ? `\n\nThe round recommends applying its findings${r.applyReason ? `: ${r.applyReason}` : "."}`
        : r.apply === false
          ? `\n\nThe round says its findings are not worth a change round${
              r.applyReason ? `: ${r.applyReason}` : "."
            }`
          : "";
    strip.title = `${r.verdict}\n\n${posted}${says}\n\nClick to open the full report`;
    strip.onclick = () => {
      ts.subView = "agentReview";
      buildWorkflowView(el, project, slug);
    };
    host.appendChild(strip);
  }

  // ── Content ──
  const body = document.createElement("div");
  body.className = "wf-body";
  host.appendChild(body);

  // ── Action bar ──
  // Tabs: below the content. Workbench: on top of it, as the next-step card —
  // "where am I" (the stepper) and "what now" sit together.
  if (!bigDrawing) {
    const actions = document.createElement("div");
    actions.className = "wf-actions";
    if (bench) host.insertBefore(actions, host.firstChild);
    else el.appendChild(actions);
    renderWfActions(actions, el, item);
    if (bench) wfFoldItemZone(actions);
  }
  if (rail) wfRenderRail(rail, el, item, ts);

  // A rebuild (the watcher's, or one after a mutation) returns to where the
  // reader was, on every sub-view.
  Promise.resolve(renderWfSubView(body, el, item, ts)).then(() => {
    if (ts.scrollTop && body.isConnected) {
      body.scrollTop = ts.scrollTop;
      ts.scrollTop = 0;
    }
  });

  // The first item anyone opens gets the item tour, once — after the window
  // tour, so a first launch is not two tours deep. Rebuilds re-check the flag.
  if (!itemTourSeen && tourSeen && !bigDrawing) {
    setTimeout(() => {
      if (!itemTourSeen && el.isConnected && el.offsetParent) startItemTour(el);
    }, 700);
  }
}

/// Workbench's outline: the item's sub-views grouped (Build, Feedback,
/// Explained, History) with counts as badges, Settings at the bottom. The
/// grouping is the pure `WfOutline.wfOutline`, fed the same list as the tabs.
/// The context rail's cards — the rail shows only when the tab is wide (the
/// header carries the same facts otherwise): the waves, the PRs at a glance
/// and the item's agents. Decided by `railModel` (wf-rail.js); each
/// card leads to the tab that holds the full story.
function wfRenderRail(rail, el, item, ts) {
  const m = railModel(item, state.sessions, { subView: ts.subView });
  const go = (view) => {
    ts.subView = view;
    buildWorkflowView(el, item.project, item.slug);
  };
  const card = (title, action) => {
    const c = document.createElement("section");
    c.className = "wf-rail-card";
    const h = document.createElement("div");
    h.className = "wf-rail-card-head";
    const t = document.createElement("span");
    t.className = "wf-actions-caption";
    t.textContent = title;
    h.appendChild(t);
    if (action) h.appendChild(action);
    c.appendChild(h);
    rail.appendChild(c);
    return c;
  };
  const link = (label, fn, title = "") => {
    const b = document.createElement("button");
    b.className = "wf-rail-link";
    b.textContent = label;
    if (title) b.title = title;
    b.onclick = fn;
    return b;
  };
  if (m.waves) {
    const c = card("Waves", link("Roadmap →", () => go("waves")));
    const now = document.createElement("p");
    now.className = "wf-rail-text";
    now.textContent = m.waves.now;
    c.appendChild(now);
    const track = document.createElement("div");
    track.className = "wf-rail-chips";
    for (const w of m.waves.track) {
      const chip = document.createElement("button");
      chip.className = `wf-chip wf-wave-chip wf-wave-chip-${w.state}`;
      chip.textContent = waveName(w.id);
      chip.title = `${w.label} — ${waveStateLabel(w.state)}`;
      chip.onclick = () => go("waves");
      track.appendChild(chip);
    }
    c.appendChild(track);
  }
  if (m.prs) {
    const refresh = document.createElement("button");
    refresh.className = "icon-btn mini";
    refresh.innerHTML = svgIcon("reload", 12);
    refresh.title = `Refresh every PR now — ${m.prs.fresh}`;
    refresh.onclick = () =>
      spinButton(refresh, async () => {
        try {
          await invoke("refresh_workflow_pr", { project: item.project, slug: item.slug, force: true });
        } catch (e) {
          flashToast(`Refresh failed: ${e}`);
        }
        await refreshWorkflows();
        buildWorkflowView(el, item.project, item.slug);
      });
    const c = card("Pull requests", refresh);
    const line = document.createElement("p");
    line.className = "wf-rail-text";
    line.textContent = `${m.prs.text} · ${m.prs.fresh}`;
    if (m.prs.errors) {
      const w = document.createElement("span");
      w.className = "wf-warn";
      w.textContent = ` · ${m.prs.errors} not refreshed`;
      line.appendChild(w);
    }
    c.appendChild(line);
    const chips = document.createElement("div");
    chips.className = "wf-rail-chips";
    for (const pr of m.prs.chips) chips.appendChild(wfPrStateChip(item, el, pr));
    c.appendChild(chips);
    if (m.prs.many)
      c.appendChild(
        link(m.prs.more ? `All pull requests (+${m.prs.more}) →` : "All pull requests →", () => go("prs"))
      );
  }
  if (m.decisions) {
    const d = card("Decisions", link("Answer →", () => go("decisions")));
    const line = document.createElement("p");
    line.className = "wf-rail-text";
    line.textContent = `${m.decisions.text} · ${m.decisions.ids.join(", ")}`;
    d.appendChild(line);
  }
  const jev = jevView(item, { pending: pendingReviewRound(item) });
  if (jev) {
    const ago = document.createElement("span");
    ago.className = "wf-jev-ago";
    ago.textContent = jev.askedAt ? agoWords(jev.askedAt) : "";
    card("🧭 Jev", ago).appendChild(wfJevRowsEl(jev, () => go("decisions")));
  }
  const c = card("Agents");
  if (!m.agents.length) {
    const none = document.createElement("p");
    none.className = "wf-rail-text dim";
    none.textContent = "No agent session yet.";
    c.appendChild(none);
  }
  for (const a of m.agents) {
    const row = document.createElement("button");
    row.className = "wf-rail-agent" + (a.running ? " running" : "");
    row.title = a.running ? "Open this session" : "Resume this session";
    const dot = document.createElement("span");
    dot.className = `wf-rail-agent-dot st-${a.status}`;
    const name = document.createElement("span");
    name.className = "wf-rail-agent-name";
    name.textContent = a.name;
    const st = document.createElement("span");
    st.className = "wf-rail-agent-status dim";
    st.textContent = a.running ? a.status || "running" : "stashed";
    row.append(dot, name, st);
    row.onclick = () => openSession(a.id, a.name);
    c.appendChild(row);
  }
}

function wfRenderOutline(subViews, active, onPick) {
  const nav = document.createElement("nav");
  nav.className = "wf-outline";
  nav.setAttribute("aria-label", "Item documents");
  const { groups, settings } = WfOutline.wfOutline(subViews, active);
  const entry = (it) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "wf-outline-item" + (it.active ? " active" : "") + (it.empty ? " empty" : "");
    b.innerHTML =
      `<span class="wf-outline-text">${escapeHtml(it.text)}</span>` +
      (it.badge ? `<span class="wf-outline-badge${it.hot ? " hot" : ""}">${it.badge}</span>` : "");
    b.title = it.empty ? `${it.text} — nothing written yet` : it.text;
    b.onclick = () => onPick(it.id);
    return b;
  };
  for (const g of groups) {
    const label = document.createElement("div");
    label.className = "wf-outline-group";
    label.textContent = g.label;
    nav.appendChild(label);
    for (const it of g.items) nav.appendChild(entry(it));
  }
  if (settings) {
    const label = document.createElement("div");
    label.className = "wf-outline-group";
    label.textContent = "Item";
    nav.appendChild(label);
    nav.appendChild(entry({ ...settings, text: "⚙ Settings" }));
  }
  return nav;
}

/// Workbench folds the Item zone (move back, park, share, abandon) into one
/// More ▾ menu, so the card leads with this step and the decisions. The menu
/// clicks the real buttons: their handlers, busy state and confirmations are
/// exactly the bar's.
function wfFoldItemZone(bar) {
  const zone = bar.querySelector(".wf-actions-item");
  if (!zone) return;
  const btns = [...zone.querySelectorAll(".wf-actions-btns > button")];
  const items = WfOutline.moreMenuItems(
    btns.map((b) => ({ text: b.textContent, danger: b.classList.contains("danger") }))
  );
  if (!items.length) return;
  zone.classList.add("wf-actions-folded");
  const more = document.createElement("button");
  more.type = "button";
  more.className = "wf-more-btn";
  more.textContent = "More ▾";
  more.title = zone.title;
  more.onclick = (ev) => {
    ev.stopPropagation();
    const r = more.getBoundingClientRect();
    showContextMenu(
      r.left,
      r.bottom + 4,
      items.map((it) => ({ label: it.label, danger: it.danger, action: () => btns[it.index].click() }))
    );
  };
  zone.querySelector(".wf-actions-btns").appendChild(more);
}

/// Ask which of the item's PRs an action applies to — the one scope question
/// every PR-shaped action goes through.
///
/// The answer is a **set**: one PR, several, or all of them. A multi-repo
/// change where three repos are ready and one is not has no expression as
/// one-or-all, and that is the normal shape of the work. Nothing is asked
/// when the action has a single candidate (or none — the caller is told
/// why), so single-PR items behave exactly as before.
///
/// Resolves `{ all, urls }`, or null when the user cancelled or the action
/// has nothing to act on.
async function pickPrScope(item, action, opts = {}) {
  const prs = itemPrs(item.meta, item.prStack, item.prNames);
  const model = prScopeModel(prs, action, opts);
  if (!model.candidates.length) {
    if (opts.quiet !== true) uiAlert(model.empty);
    return null;
  }
  if (!model.needed) return model.only;
  const picked = await uiCheckChoice({
    message: model.message,
    detail: model.detail || null,
    allLabel: model.allLabel,
    okLabel: model.okLabel,
    items: model.rows.map((r) => ({
      value: r.url,
      label: r.label,
      detail: r.detail,
      checked: r.checked,
    })),
  });
  if (!picked) return null;
  return prScopeSelection(model, picked);
}

/// The menu one PR of an item gets: everything a PR-shaped action can do,
/// scoped to that PR alone.
///
/// The action bar answers "what happens to this item"; a multi-repo item also
/// needs "what happens to *this* repository's PR", and that question has no
/// home on a bar whose buttons are about the item. Right-clicking the PR is
/// where it belongs — the PR is the thing on screen. Same list wherever a PR
/// chip appears (the item header, the ⇄ PRs dashboard), so the answer never
/// depends on which surface you happened to be looking at.
///
/// Every entry pre-picks the scope and then goes through the *same* action as
/// the bar's button — a second implementation of "mark ready" is how the two
/// end up disagreeing about what the primary does to the item's status.
/// Title fragment naming a PR's stack layer and what it builds on.
function wfPrStackHint(pr) {
  if (!pr.stack) return "";
  const parent = pr.stack.parent ? `, on ${prChipLabel({ url: pr.stack.parent, label: pr.stack.parentLabel })}` : ", the stack's base";
  return ` · stack layer ${prStackLabel(pr)}${parent}`;
}

/// The "stacking is on but these PRs do not order" warning, with the reason.
function wfStackIssueChip(issue) {
  const chip = document.createElement("span");
  chip.className = "wf-meta wf-stack-issue";
  chip.textContent = "⚠ stack unclear";
  chip.title = `PR stacking is on, but ${issue}. PR actions and reviews treat the PRs as unstacked until this is fixed.`;
  return chip;
}

function wfPrMenu(item, pr, root) {
  const scope = { all: false, urls: [pr.url] };
  const name = prChipLabel(pr);
  const entries = [
    { label: "Open", icon: "file", action: () => openLink(pr.url) },
    {
      label: "Copy URL",
      icon: "copy",
      action: async () => {
        try {
          await invoke("clipboard_write_text", { text: pr.url });
          flashToast("PR URL copied");
        } catch (e) {
          uiAlert(`Copy failed: ${e}`);
        }
      },
    },
    {
      label: "Refresh state",
      icon: "reload",
      action: async () => {
        try {
          // Forced: the passive poll is throttled per item, and someone who
          // asks for a refresh is asking about now.
          await invoke("refresh_workflow_pr", {
            project: item.project,
            slug: item.slug,
            force: true,
          });
          await refreshWorkflows();
          if (root) buildWorkflowView(root, item.project, item.slug);
          flashToast(`${name} refreshed`);
        } catch (e) {
          uiAlert(wfGhHint(e) || `Refresh failed: ${e}`);
        }
      },
    },
  ];
  // Mark ready, only where it is a real act: a non-draft is already ready and
  // a merged one cannot go back.
  if (pr.draft && prLive(pr)) {
    entries.push(null);
    entries.push({
      label: `Mark ${name} ready…`,
      icon: "pr",
      action: () => wfMarkPrReady(item, root, { scope }),
    });
  }
  // A round is one agent session on one item, so these are launches, not
  // batch actions — the menu pre-picks the PR and the composer confirms it.
  if (wfCanReview(item)) {
    entries.push(null);
    entries.push({
      label: `Code review ${name}…`,
      icon: "search",
      action: () => launchWfReview(item, root, { prUrls: [pr.url] }),
    });
    entries.push({
      label: pr.unanswered
        ? `Answer ${pr.unanswered} thread${pr.unanswered > 1 ? "s" : ""} on ${name}…`
        : `Answer comments on ${name}…`,
      icon: "inbox",
      action: () => launchWfReviewRespond(item, root, { scope }),
    });
    if (wfCanSelfReview(item) && prLive(pr)) {
      entries.push({
        label: `Post a verdict on ${name}…`,
        icon: "search",
        action: () => launchWfSelfReview(item, root, { scope }),
      });
    }
  }
  if (item.lastAgentReview) {
    entries.push({
      label: `Post round ${item.lastAgentReview.round} to ${name}…`,
      icon: "external-link",
      action: () => publishWfReview(item, { scope }),
    });
  }
  // Unlinking is a linked PR's own lifecycle — the primary's is the pipeline.
  if (!pr.primary) {
    entries.push(null);
    entries.push({
      label: "Unlink…",
      icon: "x",
      danger: true,
      action: async () => {
        if (
          !(await uiConfirm(`Stop tracking ${name} on this item? The PR itself is untouched.`))
        )
          return;
        try {
          await invoke("remove_workflow_linked_pr", {
            project: item.project,
            slug: item.slug,
            url: pr.url,
          });
          await refreshWorkflows();
          if (root) buildWorkflowView(root, item.project, item.slug);
        } catch (e) {
          uiAlert(`Unlink failed: ${e}`);
        }
      },
    });
  }
  return entries;
}

/// Flip drafts to ready-for-review — the validation step.
///
/// Which drafts is the human's call, and on a multi-repo item it is the whole
/// question: "ready for review" is a statement about one repository's change,
/// so a five-repo item announcing all five at once is a release while flipping
/// one is a step. Only the primary advances the item to `pr-ready` (linked PRs
/// never drive status), and flips are best-effort per repository — one repo's
/// `gh` failure is reported, not allowed to decide the others' outcome.
///
/// `scope` lets a caller that already picked (the per-PR menu) skip the
/// picker; the confirmation still runs, because that is what is being
/// confirmed.
async function wfMarkPrReady(item, root, { scope = null, confirmed = false } = {}) {
  const prs = itemPrs(item.meta, null, item.prNames);
  const picked = scope || (await pickPrScope(item, "markReady"));
  if (!picked) return;
  const warn =
    item.openAnnotations > 0
      ? ` ${item.openAnnotations} comment${item.openAnnotations > 1 ? "s are" : " is"} still open —`
      : "";
  const what = prScopeSummary(picked, prs);
  if (
    !confirmed &&
    !(await uiConfirm(
      `This is the validation step:${warn} flip ${what} to ready-for-review?`,
      "Mark ready"
    ))
  )
    return;
  const run = async (target) => {
    try {
      const r = await invoke("mark_workflow_pr_ready", {
        project: target.project,
        slug: target.slug,
        prs: picked.urls,
      });
      // The status only moves on the primary, so say when it didn't:
      // otherwise a linked-only flip looks like a stage that failed. Keyed on
      // whether the primary actually flipped, not on the resulting status —
      // an item already at PR READY would otherwise claim it advanced again.
      const primaryUrl = (prs.find((p) => p.primary) || {}).url;
      const moved = !!primaryUrl && r.flipped.includes(primaryUrl);
      flashToast(
        `Ready for review: ${prScopeSummary({ urls: r.flipped }, prs)}` +
          (moved ? "" : ` · item stays at ${wfStatusInfo(item.meta.status).label}`)
      );
      if (r.failed.length)
        uiAlert(`Some drafts could not be flipped:\n${r.failed.join("\n")}`);
      await refreshWorkflows();
      if (root) buildWorkflowView(root, target.project, target.slug);
    } catch (e) {
      // PR-identity gaps recover in place: paste the URL, retry. The retry
      // re-picks — recovery re-attached the PR, so the failed URL is no
      // longer one the item tracks.
      if (await wfPrRecovery(target, e, (fresh) => wfMarkPrReady(fresh, root, { confirmed: true })))
        return;
      uiAlert(wfGhHint(e) || `Mark ready failed: ${e}`);
    }
  };
  await run(item);
}

/// Open the item's PRs — whichever of them you pick.
///
/// Opening all of a multi-repo item's PRs is one legitimate intent (reviewing
/// three repos' halves of one change) and opening exactly one is another;
/// this used to only do the first, so getting to a single PR meant closing
/// two tabs. The first link takes a split pane; the rest land as background
/// tabs — one split per PR would shred the layout into slivers. Already-open
/// PRs are left where they are, not duplicated (background mode never
/// dedupes: for its other caller, in-page window.open, a fresh tab is the
/// correct browser semantics). Falls back to the system browser when the
/// embedded panel is unavailable.
async function openWorkflowPr(item) {
  const sel = await pickPrScope(item, "open");
  if (!sel) return;
  openLinks(
    sel.urls,
    sel.urls.length > 1 ? `${sel.urls.length} pull requests for this item` : sel.urls[0]
  );
}

/// Label for the open-PR action: says how many PRs the item has, and — by the
/// ellipsis, the convention the rest of the bar uses — that the click asks
/// which of them rather than opening all.
function wfOpenPrLabel(item) {
  const prs = itemPrs(item.meta, null, item.prNames);
  return prs.length > 1 ? `Open PRs (${prs.length})${prScopeSuffix(prs, "open")}` : "Open PR";
}

/// Launches whose status line is on screen, keyed the way the backend keys its
/// `launch-stage` events: `<project>/<slug>` for an agent launch, the session
/// name for a worktree session. A set rather than one value so two launches at
/// once don't take each other's line down on the way out.
const wfLaunching = new Set();

/// The line for one launch step. Pure, and the only place the set-up is put
/// into words — the backend sends the step and its data, never the sentence.
function launchStageLine(p) {
  const b = p.branch ? `“${p.branch}”` : "";
  switch (p.stage) {
    case "read":
      return "Reading the item…";
    case "branch":
      return `Checking that the branch ${b} is free…`;
    case "worktree":
      // Says why it is about to sit there: this is the 44-second step, and a
      // percentage with no explanation reads as a stall rather than a copy.
      return `Creating the worktree ${b} — a first launch checks out the whole repo`;
    case "checkout":
      return `Checking out the repository — ${p.percent}% (${p.files}/${p.total} files)`;
    case "measure":
      return "Measuring the change to size the review…";
    case "record":
      return "Recording the launch…";
    case "spawn":
      return "Starting the agent session…";
    default:
      return "Setting up…";
  }
}

listen("launch-stage", (event) => {
  const p = event.payload;
  // Only a launch one of the callers below is watching gets to repaint the
  // line — a worktree session created elsewhere reports under its own key.
  if (!wfLaunching.has(p.key)) return;
  showProgress(launchStageLine(p));
}).catch((e) => console.error("launch-stage listen failed:", e));

/// Agent-CLI availability, fetched per launch: a binary installed or removed
/// since boot must show up in the very next picker.
async function wfAgentSettings() {
  try {
    const cfg = await invoke("get_agent_settings");
    setAgents(cfg.agents);
    return cfg;
  } catch (_) {
    return {};
  }
}

/// The agent a start runs on. Asks only under the `ask` setting (the item's,
/// else the global one) — every agent listed, one whose binary does not
/// resolve greyed with the reason; otherwise the fixed setting, unasked.
/// Resolves to the agent, or null when cancelled.
async function pickWfAgent(item, job) {
  const settings = await wfAgentSettings();
  if (!wfAgentAsks(item.meta.agentSetting, settings)) {
    return wfFixedAgent(item.meta.agentSetting, settings);
  }
  const def = wfAgentDefault(item.meta.agent, settings);
  return uiChoice({
    message: `Run ${wfSessionName(item, job)} on which agent?`,
    detail: "A relaunch or an auto-applied round stays on the agent picked here.",
    choices: wfAgentChoices(settings).map((c) => ({
      label: c.available ? c.label : `${c.label} (not installed)`,
      value: c.value,
      primary: c.value === def,
      disabled: !c.available,
      title: c.reason,
    })),
  });
}

/// The agent a round stopped on its usage limit goes on with: any installed
/// one but the agent it ran on. Null when dismissed.
async function pickOtherWfAgent(item, job) {
  const settings = await wfAgentSettings();
  const from = item.meta.agent || baseAgent();
  const choices = wfAgentChoices(settings).filter((c) => c.value !== from);
  if (!choices.some((c) => c.available)) {
    const others = choices.map((c) => c.label).join(" or ");
    uiAlert(`No other agent CLI is installed — install ${others || "another one"}, or set its binary in Settings → Connections.`);
    return null;
  }
  const first = choices.find((c) => c.available);
  return uiChoice({
    message: `Continue ${wfSessionName(item, job)} on which agent?`,
    detail: "The stopped session ends; a new one on this agent carries on from what it did.",
    choices: choices.map((c) => ({
      label: c.available ? c.label : `${c.label} (not installed)`,
      value: c.value,
      primary: c === first,
      disabled: !c.available,
      title: c.reason,
    })),
  });
}

/// The change-request composer's agent row: a <select> whose unavailable
/// agents are disabled options carrying the reason. Availability arrives
/// async; a pick made before it lands is kept unless that agent turned out to
/// be unavailable. Hidden unless the agent setting is `ask`, the select then
/// holding the fixed agent.
function wfAgentSelect(item) {
  const sel = document.createElement("select");
  sel.className = "wf-agent-select";
  sel.title = "Which agent CLI this round runs on";
  let touched = false;
  sel.addEventListener("change", () => (touched = true));
  const fill = (settings) => {
    const keep = touched ? sel.value : null;
    sel.replaceChildren();
    const choices = wfAgentChoices(settings);
    for (const c of choices) {
      const o = document.createElement("option");
      o.value = c.value;
      o.textContent = c.available ? c.label : `${c.label} (not installed)`;
      o.disabled = !c.available;
      o.title = c.reason;
      sel.appendChild(o);
    }
    const asks = wfAgentAsks(item.meta.agentSetting, settings);
    sel.hidden = !asks;
    const keepOk = keep && choices.some((c) => c.value === keep && c.available);
    sel.value = !asks
      ? wfFixedAgent(item.meta.agentSetting, settings)
      : keepOk
        ? keep
        : wfAgentDefault(item.meta.agent, settings);
  };
  // Until the settings land, a composer is built as though it asks.
  fill({ workflowAgent: "ask" });
  wfAgentSettings().then(fill);
  return sel;
}

/// The review composer's agent question: a radio group shaped like the
/// round's other dimensions, so it is asked on the same screen and not
/// missed as a dropdown below the fold. Same rules as `wfAgentSelect` —
/// hidden unless the agent setting is `ask`, `value()` then the fixed agent.
function wfAgentGroup(item) {
  const fs = document.createElement("fieldset");
  fs.className = "wf-review-group";
  const lg = document.createElement("legend");
  lg.textContent = "Which agent runs it?";
  fs.appendChild(lg);
  let touched = false;
  let fixed = null;
  fs.addEventListener("change", () => (touched = true));
  const checked = () => {
    const el = fs.querySelector("input:checked");
    return el ? el.value : null;
  };
  const fill = (settings) => {
    const keep = touched ? checked() : null;
    for (const row of fs.querySelectorAll(".wf-review-opt")) row.remove();
    const asks = wfAgentAsks(item.meta.agentSetting, settings);
    fs.hidden = !asks;
    fixed = asks ? null : wfFixedAgent(item.meta.agentSetting, settings);
    const choices = wfAgentChoices(settings);
    const keepOk = keep && choices.some((c) => c.value === keep && c.available);
    const def = keepOk ? keep : wfAgentDefault(item.meta.agent, settings);
    for (const c of choices) {
      const row = document.createElement("label");
      row.className = "wf-review-opt";
      const input = document.createElement("input");
      input.type = "radio";
      input.name = "wf-review-agent";
      input.value = c.value;
      input.disabled = !c.available;
      input.checked = c.value === def;
      const text = document.createElement("span");
      text.className = "wf-review-opt-text";
      const label = document.createElement("span");
      label.className = "wf-review-opt-label";
      label.textContent = c.available ? c.label : `${c.label} (not installed)`;
      const detail = document.createElement("span");
      detail.className = "wf-review-opt-detail";
      detail.textContent = !c.available
        ? c.reason
        : c.detail + (c.value === item.meta.agent ? " · this item's last agent" : "");
      text.append(label, detail);
      row.append(input, text);
      fs.appendChild(row);
    }
  };
  // Until the settings land, the group is built as though it asks.
  fill({ workflowAgent: "ask" });
  wfAgentSettings().then(fill);
  return { fs, value: () => fixed || checked() || wfAgentDefault(item.meta.agent, {}) };
}

/// Launch (or relaunch) the workflow agent for a phase and open its session
/// tab split next to the workflow tab. `opts` carries the composer's launch
/// choices: `interactive` (tri-state; null = the skill asks in-session) and
/// `skill` (executor override; null = clash-workflow).
///
/// The status line is not decoration. A launch is a sequence of set-up steps
/// — read the item, claim the branch, check out a worktree (28k files and the
/// better part of a minute on a large repo), record the launch, spawn — and
/// the only sign of any of it used to be a disabled button, read, reasonably,
/// as "loading forever, the agent never started". So every step announces
/// itself from the first frame, and the backend refuses a second launch of the
/// same item while this one runs (`already-launching:`), because clicking
/// again is exactly what a silent minute invites and two agents on one item is
/// the one thing the phase split forbids.
async function launchWfAgent(item, phase, root, branch = null, opts = {}) {
  // `home`: the workspace the session belongs to — where the click happened,
  // read before anything awaits; automatic launches pass the item's.
  opts = { ...opts, home: opts.home || ws() };
  // `agent`: undefined asks; null keeps the item's (relaunch, auto-apply).
  if (opts.agent === undefined) {
    const agent = await pickWfAgent(item, phase);
    if (agent === null) return;
    opts = { ...opts, agent };
  }
  const key = `${item.project}/${item.slug}`;
  wfLaunching.add(key);
  // Immediate: the backend's first step lands a round-trip later, and the
  // acknowledgement of the click must not wait on it.
  showProgress(`Setting up ${wfSessionName(item, phase)}…`);
  try {
    const sid = await invoke("start_workflow_agent", {
      project: item.project,
      slug: item.slug,
      phase,
      branch,
      skill: opts.skill || null,
      interactive: opts.interactive ?? null,
      agent: opts.agent,
      // A multi-wave item's round: the waves picked for it. Null keeps the
      // current scope (a change round, a relaunch).
      waves: opts.waves || null,
      // The round's last agent stopped on its usage limit: the new one carries on.
      takeover: opts.takeover || null,
      // An automatic launch names the status it decided on.
      expectStatus: opts.expectStatus || null,
      cols: 120,
      rows: 40,
    });
    showProgress(`Opening ${wfSessionName(item, phase)}…`);
    await refreshSessions();
    await openSession(sid, wfSessionName(item, phase), { home: opts.home });
    await refreshWorkflows();
    if (root) buildWorkflowView(root, item.project, item.slug);
    return true;
  } catch (e) {
    // The launch is over on every branch below, so its status line goes now —
    // before the branch-name prompt appears over the top of a line claiming a
    // checkout is still running.
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
    // The default branch name (the slug) already exists in the repo — ask
    // what to call this workflow's branch and retry with it.
    const msg = String(e);
    // Nothing failed — the item is already starting an agent.
    if (msg.includes("already-launching:")) {
      if (!opts.quiet) flashToast("This item's agent is already starting…");
      return opts.quiet ? true : undefined;
    }
    // Nobody clicked: say it once, never a dialog (`wfDispatch` backs off).
    // An item that moved meanwhile is not a failure, and not worth a word.
    if (opts.quiet) {
      if (msg.includes("item-moved:")) return true;
      flashToast(`${item.meta.title || item.slug}: could not start on its own — ${wfShort(msg, 160)}`);
      return false;
    }
    if (msg.startsWith("branch-exists:")) {
      const taken = msg.slice("branch-exists:".length);
      const next = await uiPrompt(
        `Branch "${taken}" already exists in this repo — branch name for this workflow:`,
        `${taken}-2`
      );
      if (next === null) return;
      const name = next.trim();
      if (!name) return;
      // `await`, not a bare `return` of the promise: the retry uses the same
      // key, and a returned-but-unawaited promise lets this function's
      // `finally` run *after* the retry has already registered that key —
      // deleting it out from under a launch that then reports no progress at
      // all. Awaiting puts the cleanup after the retry's own.
      return await launchWfAgent(item, phase, root, name, opts);
    }
    uiAlert(`Agent launch failed: ${e}`);
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
}

/// Launch one agent review round via the composer. The *target* is not asked —
/// it follows from the item's status (plan at plan-review, code everywhere
/// else), because the other choice has nothing to read.
///
/// Rounds are unbounded by design: the reviewer returns the item to the status
/// it started in, so this same button is available again the moment it finishes.
async function launchWfReview(item, root, opts = {}) {
  // A plan-vs-changes round is read beside the two explanations, so the ones
  // describing an older iteration are offered for a refresh in the same
  // dialog — pre-ticked, since three documents that disagree about which
  // change they describe are worse than one.
  const refresh =
    opts.target === "drift" ? staleExplanations(item, (t) => canExplain(item, t)) : [];
  // The composer offers the review teams, so it needs the presets.
  if (!state.teamPresets || !state.teamsSettings) await loadTeams();
  const picked = await wfComposeReviewRound(item, { ...opts, refresh });
  if (!picked) return;
  // A one-pass check run (plus any explanation refresh ticked alongside), so
  // a standalone round resumes and applies exactly like a batch of them.
  const ctx = wfChecksCtx(item);
  // A code review that ends in a verdict is passSpec("review", { publish:
  // "verdict" }) — the catalogue turns it into the verdict round.
  const id = opts.target === "drift" ? "drift" : "review";
  const passes = [
    passSpec(id, { depth: picked.depth, publish: picked.publish, prUrls: picked.prUrls, team: picked.team }, ctx),
    ...(picked.refresh || []).map((t) => passSpec(t, {}, ctx)),
  ];
  await wfStartRun(item, passes, {
    interactive: picked.interactive,
    autoApply: picked.autoApply,
    agent: picked.agent,
  });
}

/// Open the code-review composer with "post a verdict" picked, scoped to the
/// PRs a caller already chose (a PR chip's menu). The composer still shows
/// every other way the round can end: a verdict is an outcome of the code
/// review, not a reviewer of its own.
async function launchWfSelfReview(item, root, { scope = null } = {}) {
  await launchWfReview(item, root, { target: "self-review", prUrls: scope ? scope.urls : null });
}

/// The PRs a verdict round posts on: the composer's ticked PR rows when it
/// has any (kept to the PRs a verdict can be posted on), else the scope
/// rule's default — every open PR of the item.
function wfVerdictUrls(item, ticked) {
  const open = new Set(prActionCandidates(itemPrs(item.meta, null, item.prNames), "selfReview").map((p) => p.url));
  const picked = (ticked || []).filter((u) => open.has(u));
  return picked.length ? picked : wfDefaultPrUrls(item, "selfReview");
}

/// Whether a code review may end in a verdict: a reviewable stage with a
/// built change (nothing exists at draft or plan-review) and an open PR to
/// post on.
function wfCanSelfReview(item) {
  if (!wfCanReview(item)) return false;
  if (["draft", "plan-review"].includes(item.meta.status)) return false;
  return prActionCandidates(itemPrs(item.meta, null, item.prNames), "selfReview").length > 0;
}

/// Launch a respond round: the agent reads the PR's review comments, fixes
/// the trivial ones with commits, replies on each thread, and mirrors the
/// rest into the item's comment queue. Its own action, not a publish mode
/// buried two dialogs deep — answering reviewers is a different job from
/// producing a fresh review, and a job you can't see is a job you don't have.
/// A multi-repo item picks which PRs the round serves — one, several, or all
/// of them: the reviewers of one change are spread across its repositories,
/// and one round answering all of them is one pass, not several. The picks
/// ride the kickoff (`PR: <url>[, <url>]`) and `meta.review.prUrls`.
async function launchWfReviewRespond(item, root, { scope = null } = {}) {
  const prs = itemPrs(item.meta, null, item.prNames);
  const sel = scope || (await pickPrScope(item, "respond"));
  if (!sel || !sel.urls.length) return;
  const picked = prs.filter((p) => sel.urls.includes(p.url));
  // What the confirmation is about: one PR by name, several by count — and
  // the thread total across exactly the PRs picked, not across the item, so
  // the number the human agrees to is the number the round will work on.
  const prName =
    picked.length > 1
      ? `${picked.length} pull requests`
      : picked[0].primary && picked[0].number
        ? `#${picked[0].number}`
        : prChipLabel(picked[0]);
  const known = picked.filter((p) => p.unanswered != null);
  const count = known.length ? known.reduce((n, p) => n + p.unanswered, 0) : null;
  if (!(await uiConfirm(answerCommentsConfirm(prName, count), "Launch"))) return;
  await wfStartRun(item, [passSpec("respond", { prUrls: sel.urls }, wfChecksCtx(item))]);
}

/// Mirror of the backend's `workflow_session_name`: the item title (shortened,
/// `wf-<slug>` when empty) followed by the job — or the bare job when the
/// item's Settings tab turned the prefix off. Used for the tab title in the
/// instant before the registry name lands on the next session refresh.
function wfSessionName(item, job) {
  if (item.meta.bareSessionNames) return job;
  const t = (item.meta.title || "").trim();
  const prefix = t ? (t.length > 28 ? `${t.slice(0, 27)}…` : t) : `wf-${item.slug}`;
  return `${prefix} · ${job}`;
}

/// Mirrors `application::workflow::review_job` — the tab title for the instant
/// before the registry name lands, so a spelling of its own shows up as a
/// flicker of a word nothing else says.
function wfRoundJob(target, publish) {
  if (target === "explain-diff") return "explain changes";
  if (target === "explain-plan") return "explain plan";
  if (target === "drift") return "plan vs changes";
  if (target === "self-review") return "PR verdict";
  return publish === "respond-pr-comments" ? "answer PR comments" : "review";
}

/// Recovery for PR-identity errors (`no-pr:` / `pr-number-unknown:` from the
/// backend): instead of a dead-end alert, ask for the missing piece — the PR
/// URL — attach it, and retry the original action once. The user keeps
/// working; the underlying data gap can be fixed in parallel. Returns true
/// when the error was handled (recovered, retried, or the user declined).
async function wfPrRecovery(item, err, retry) {
  const msg = String(err);
  const noPr = msg.startsWith("no-pr:");
  if (!noPr && !msg.startsWith("pr-number-unknown:")) return false;
  const url = await uiPrompt(
    noPr
      ? "This item has no PR recorded — paste the PR URL to attach it and continue:"
      : "clash can't tell the PR number from what's recorded — paste the PR URL to re-attach it and continue:"
  );
  if (!url || !url.trim()) return true; // declined: handled, nothing to retry
  try {
    await invoke("attach_workflow_pr", {
      project: item.project,
      slug: item.slug,
      url: url.trim(),
    });
    await refreshWorkflows();
  } catch (e) {
    uiAlert(`Attach failed: ${e}`);
    return true;
  }
  if (retry) await retry(wfItem(item.project, item.slug) || item);
  return true;
}

/// The item's worktree folder is gone (`worktree-missing:` — deleted outside
/// git): offer to check a branch out at the same path again, then retry. True
/// when handled.
async function wfWorktreeRecovery(item, err, retry) {
  const msg = String(err);
  if (!msg.startsWith("worktree-missing:")) return false;
  const path = msg.slice("worktree-missing:".length).trim();
  const { project, slug } = item;
  let choices = [];
  try {
    choices = await invoke("workflow_worktree_restore_choices", { project, slug });
  } catch (e) {
    uiAlert(`This item's worktree is gone (${path}), and clash could not list its branches: ${e}`);
    return true;
  }
  let branch = await uiListChoice({
    message:
      `This item's worktree folder is gone: ${path}. Pick the branch to check out there again. ` +
      "Commits live on the branches; only uncommitted changes in the deleted folder are lost.",
    items: [
      ...choices.map((c) => ({ label: c.branch, detail: c.why, value: c.branch })),
      { label: "Another branch…", value: "" },
    ],
  });
  if (branch === null) return true;
  if (!branch) {
    branch = ((await uiPrompt("Branch to check out in the item's worktree:")) || "").trim();
    if (!branch) return true;
  }
  const key = `${project}/${slug}`;
  wfLaunching.add(key);
  showProgress(`Recreating the worktree on “${branch}”…`);
  try {
    await invoke("restore_workflow_worktree", { project, slug, branch });
  } catch (e) {
    uiAlert(`Recreating the worktree failed: ${e}`);
    return true;
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
  flashToast(`Worktree recreated on “${branch}”`);
  await refreshWorkflows();
  if (retry) await retry(wfItem(project, slug) || item);
  return true;
}

/// A new PR whose parent layer cannot be told (`stack-unclear:` — stacking is
/// on and several linked PRs could be it): ask which branch it builds on,
/// save that as the item's diff base, and retry. True when handled.
async function wfStackRecovery(item, err, retry) {
  const msg = String(err);
  if (!msg.startsWith("stack-unclear:")) return false;
  const branch = await uiPrompt(
    `PR stacking is on, but ${msg.slice("stack-unclear:".length).trim()}\n\nWhich branch does this item's PR build on? It is saved as the item's diff base (⚙ Settings).`
  );
  if (!branch || !branch.trim()) return true;
  try {
    await invoke("set_workflow_item_settings", { project: item.project, slug: item.slug, base: branch.trim() });
    await refreshWorkflows();
    if (retry) await retry(wfItem(item.project, item.slug) || item);
  } catch (e) {
    uiAlert(wfGhHint(e) || `${e}`);
  }
  return true;
}

/// Launch one explanation round alongside whatever the item is doing, so its
/// session is registered, named and opened like every other round's. Every
/// *judging* round goes through a check run instead (`wfStartRun`).
///
/// `focus` is what the round must settle, in the human's words — the plan
/// explanation's "dive deeper into part 3".
async function spawnWfExplainer(item, root, target, focus, detail = null) {
  const home = ws();
  // Same `agent` rule as `launchWfAgent`.
  const agent = await pickWfAgent(item, "explain");
  if (agent === null) return;
  // Same status line as the executor launch: the spawn alone is long enough
  // that a bare disabled button reads as nothing happening.
  const key = `${item.project}/${item.slug}`;
  wfLaunching.add(key);
  showProgress(`Setting up an explanation for ${item.meta.title || item.slug}…`);
  try {
    const sid = await invoke("start_workflow_review_agent", {
      project: item.project,
      slug: item.slug,
      // A focused explanation digs deeper into what it was pointed at.
      depth: focus ? "deep" : "standard",
      publish: "local",
      interactive: null,
      target,
      prUrls: null,
      autoApply: false,
      focus,
      // null = the `workflows.explain_detail` setting.
      detail,
      agent,
      cols: 120,
      rows: 40,
    });
    showProgress("Opening the explanation session…");
    await refreshSessions();
    await openSession(sid, wfSessionName(item, wfRoundJob(target, "local")), { home });
    await refreshWorkflows();
    if (root) buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    // Nothing failed — this explanation is already starting.
    if (String(e).includes("already-launching:")) flashToast("This explanation is already starting…");
    else uiAlert(`Explanation launch failed: ${e}`);
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
}

/// Open the change-request composer and record what it returns.
///
/// Top level because two surfaces open it: the action bar's ✎ Request changes,
/// and reading a plan explanation that shows the wrong shape — that means the
/// *plan* needs a round, and saying so is the same act as any other change
/// request, through the same composer and the same snapshotting flow.
async function wfRequestChanges(item, root, target = "diff", prefill = "", appliedKeys = null) {
  const home = ws();
  const annotations = target === "plan" ? [] : await wfOpenAnnotations(item);
  const req = await wfComposeChangeRequest({
    item,
    target,
    annotations,
    prefill,
    onJump: (annId) => wfJumpToAnnotation(root, item.project, item.slug, annId),
  });
  if (!req) return;
  const record = async () => {
    await invoke("workflow_request_changes", {
      project: item.project,
      slug: item.slug,
      note: req.note || null,
      park: req.park.length ? req.park : null,
      // A check run's rounds, when the note was composed from them: stamping
      // them is what closes the run as applied.
      appliedKeys,
    });
    req.clearDraft();
    await refreshWorkflows();
    if (req.launch) {
      const fresh = wfItem(item.project, item.slug) || item;
      // The phase follows the stage the changes were requested at, never the
      // note's wording: only at plan-review is the plan the artifact.
      await launchWfAgent(
        fresh,
        changeRoundPhase(item.meta.status),
        root,
        null,
        { ...req.launch, home }
      );
    } else {
      buildWorkflowView(root, item.project, item.slug);
    }
  };
  const failed = (e) => uiAlert(`Request changes failed: ${e}`);
  try {
    await record();
  } catch (e) {
    if (!(await wfWorktreeRecovery(item, e, () => record().catch(failed)))) failed(e);
  }
}

/// The note that applies one review round, composed from the round's own
/// findings. Reads `agent-review.md` because the summary carries the verdict,
/// not the findings — those are the work.
async function wfApplyReviewNoteFor(item, round, target) {
  let md = "";
  try {
    md = await invoke("get_workflow_doc", {
      project: item.project,
      slug: item.slug,
      doc: "agent-review.md",
    });
  } catch (e) {
    console.error("get_workflow_doc(agent-review.md) failed:", e);
  }
  // Always the latest section: the round being applied is the pending one, and
  // "the latest" needs no number — which is what keeps this correct now that
  // numbers restart per phase.
  return applyReviewNote(round, latestAgentRoundFindings(md), target);
}

/// Record a change round with `note` and launch the executor on it. The one
/// mechanism behind both ways of applying a review — the button and the
/// pre-authorized hand-back — so neither can drift into skipping the snapshot
/// that versions the plan.
async function wfRecordAndRevise(item, root, note, agent = undefined, appliedKeys = null, home = ws()) {
  // Asked before anything is recorded: cancelling must not leave a round
  // queued that nobody launched.
  if (agent === undefined) {
    agent = await pickWfAgent(item, changeRoundPhase(item.meta.status));
    if (agent === null) return;
  }
  await invoke("workflow_request_changes", {
    project: item.project,
    slug: item.slug,
    note,
    park: null,
    appliedKeys,
  });
  await refreshWorkflows();
  const fresh = wfItem(item.project, item.slug) || item;
  // Same rule as the composer's launch-now: the round applies the artifact of
  // the stage it was requested at. `item` is the pre-request item, so its
  // status is that stage — `fresh` is already `changes-requested`.
  await launchWfAgent(fresh, changeRoundPhase(item.meta.status), root, null, {
    interactive: interactiveParam(item.meta.interactionDefault),
    agent,
    home,
  });
}
