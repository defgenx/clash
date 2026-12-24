// Workflow items on the phone — the pure half of its Workflows tab and item
// view (docs/remote.md → Workflows). The server is the authority on what may
// happen (`application::remote_workflow::plan`); `itemActions` mirrors those
// rules only so the page offers what will be accepted. Keep the two in sync.
(function () {
  "use strict";
  const pipe = () => (typeof module !== "undefined" && module.exports ? require("./wf-pipeline.js") : window);

  const FINISHED = ["done", "abandoned"];
  const CLOSABLE = ["diff-review", "pr-draft", "pr-ready"];
  const LAUNCHABLE = ["plan", "revise", "implement"];
  /// Mirrors `remote_workflow::MAX_NOTE`.
  const MAX_NOTE = 8000;

  /// The checks a device may start, by wire name (`ReviewTarget`).
  const PASSES = {
    plan: { label: "Plan review", what: "Judges plan.md against the code before it is built." },
    "explain-plan": { label: "Explain the plan", what: "What the implementation is going to do — judges nothing." },
    diff: { label: "Code review", what: "Reviews the change, findings kept as comments here." },
    drift: { label: "Plan vs changes", what: "Is this the change the plan agreed to build?" },
    "explain-diff": { label: "Explain the changes", what: "What the change did — judges nothing." },
  };

  const STAGE = {
    draft: "Nothing has started yet.",
    planning: "The agent is writing the plan.",
    "plan-review": "The plan is waiting for your review.",
    "changes-requested": "Your change request is recorded — launch the round.",
    implementing: "The agent is building it.",
    reviewing: "An agent review round is running.",
    "diff-review": "The changes are ready for your review.",
    "pr-draft": "A draft PR is open.",
    "pr-ready": "The PR is ready for review.",
    done: "Finished.",
    abandoned: "Abandoned.",
  };

  const DOCS = [
    { name: "plan.md", label: "Plan", has: (i) => i.hasPlan },
    { name: "handoff.md", label: "Hand-off", has: (i) => !!i.handoff },
    { name: "review.md", label: "Change requests", has: (i) => i.hasReview },
    { name: "agent-review.md", label: "Agent reviews", has: (i) => i.hasAgentReview },
    { name: "explain-plan.md", label: "Plan explained", has: (i) => !!(i.planExplain && i.planExplain.md) },
    { name: "explain-plan.html", label: "Plan drawn", has: (i) => !!(i.planExplain && i.planExplain.html) },
    { name: "explain-diff.md", label: "Changes explained", has: (i) => !!(i.diffExplain && i.diffExplain.md) },
    { name: "explain-diff.html", label: "Changes drawn", has: (i) => !!(i.diffExplain && i.diffExplain.html) },
    { name: "drift.md", label: "Plan vs changes", has: (i) => !!(i.driftReport && i.driftReport.md) },
  ];

  const meta = (item) => (item && item.meta) || {};
  const keyOf = (item) => `${item.project}/${item.slug}`;
  const working = (item) => !!(meta(item).sessionId && item.agentAlive);

  /// Mirrors `remote_workflow::waves_hold`.
  function wavesHold(item) {
    const b = item && item.waves;
    return !!(b && (b.issue || (b.waves || []).some((w) => w.state !== "done")));
  }

  /// Mirrors `remote_workflow::device_passes`.
  function devicePasses(item) {
    const m = meta(item);
    if (m.status === "plan-review") return ["plan", "explain-plan"];
    if (CLOSABLE.includes(m.status)) {
      return m.mode === "review-only" ? ["diff", "explain-diff"] : ["diff", "drift", "explain-diff"];
    }
    return [];
  }

  /// The phase a Launch would start, or null — `remote_workflow::plan`'s Launch arm.
  function launchPhase(item) {
    const m = meta(item);
    const s = m.status;
    if (s === "draft") return (m.mode || "full") === "full" ? "plan" : null;
    if ((s === "planning" || s === "implementing") && !working(item)) {
      return m.phase || (s === "planning" ? "plan" : "implement");
    }
    if (s === "changes-requested") return m.phase || "revise";
    return null;
  }

  function launchLabel(item, phase) {
    const s = meta(item).status;
    if (s === "draft") return "Start planning";
    if (s === "changes-requested") return phase === "revise" ? "Revise the plan" : "Launch the fix round";
    return item.agentResumable ? "Resume the agent" : "Relaunch the agent";
  }

  /// What this device may do on an item: `actions` (each with its wire `op`,
  /// or a `sheet` that composes one) and `notes` (why something is left to the desktop).
  function itemActions(item) {
    const m = meta(item);
    const s = m.status;
    const actions = [];
    const notes = [];
    const phase = launchPhase(item);
    if (phase && LAUNCHABLE.includes(phase)) {
      actions.push({
        id: "launch",
        icon: "▶",
        label: launchLabel(item, phase),
        tone: "primary",
        op: { op: "launch" },
        done: "Agent launched",
      });
    } else if (phase) {
      notes.push("This round opens a pull request — launch it on the desktop.");
    }
    if (s === "plan-review") {
      if (wavesHold(item)) {
        notes.push("This plan ships in waves — pick the ones to start on the desktop.");
      } else {
        actions.push({
          id: "approve-plan",
          icon: "✓",
          label: "Approve & implement",
          tone: "primary",
          op: { op: "approve-plan", launch: true },
          done: "Plan approved — implementing",
        });
        actions.push({
          id: "approve-plan-only",
          icon: "✓",
          label: "Approve, start later",
          tone: "",
          op: { op: "approve-plan", launch: false },
          done: "Plan approved",
        });
      }
    }
    if (pipe().WF_PARKED_STATUSES.includes(s)) {
      actions.push({ id: "request-changes", icon: "✎", label: "Request changes", tone: "", sheet: "compose" });
    }
    if (CLOSABLE.includes(s)) {
      if (wavesHold(item)) {
        notes.push("Waves are still open — sign them off on the desktop.");
      } else {
        actions.push({
          id: "approve-done",
          icon: "✓",
          label: "Approve → done",
          tone: s === "diff-review" && !(m.pr && m.pr.url) ? "primary" : "",
          op: { op: "approve-done" },
          done: "Marked done",
        });
      }
    }
    if (s === "reviewing") {
      actions.push({
        id: "end-round",
        icon: "■",
        label: "End the round",
        tone: "danger",
        op: { op: "end-round" },
        done: "Round ended",
      });
    }
    const passes = devicePasses(item);
    if (passes.length && !item.run) {
      actions.push({ id: "check", icon: "🔍", label: "Run checks…", tone: "", sheet: "checks" });
    }
    return { actions, notes };
  }

  /// The checklist a "Run checks" sheet shows; the stage's review is ticked.
  function checkChoices(item) {
    return devicePasses(item).map((id, i) => ({ id, ...PASSES[id], checked: i === 0 }));
  }

  /// The body a Run checks sheet posts, or an error to show.
  function checkOp(ticked, interactive) {
    const passes = [...new Set(ticked)].filter((p) => PASSES[p]);
    if (!passes.length) return { error: "Pick at least one check." };
    return { op: { op: "check", passes, interactive: interactive === null ? undefined : !!interactive } };
  }

  /// The body a Request changes sheet posts, or an error to show.
  function changeOp(note, launch) {
    const text = String(note || "").trim();
    if (!text) return { error: "Say what to change." };
    if ([...text].length > MAX_NOTE) return { error: `Keep it under ${MAX_NOTE} characters.` };
    return { op: { op: "request-changes", note: text, launch: !!launch } };
  }

  /// The row id the GUI lists the item's agent under (a `/clear` or a resume
  /// re-keys it), or "" when no agent was recorded.
  function agentRow(item) {
    const sid = meta(item).sessionId;
    if (!sid) return "";
    return (item.sessionRows && item.sessionRows[sid]) || sid;
  }

  /// The one thing to do next: `{ title, text, go?, action? }` — `go` names a
  /// place (`session` | `decisions`), `action` one of `itemActions`' ids.
  function nextStep(item, actions, openCount) {
    const m = meta(item);
    const s = m.status;
    const has = (id) => actions.some((a) => a.id === id);
    if (FINISHED.includes(s)) return { title: s === "done" ? "Done" : "Abandoned", text: STAGE[s] };
    if (s === "reviewing") {
      const r = m.review || {};
      return {
        title: "Review round running",
        text: `${PASSES[r.target] ? PASSES[r.target].label : "A review"} is at work — it hands back by itself.`,
        go: agentRow(item) ? "session" : undefined,
      };
    }
    if (working(item)) return { title: "Agent at work", text: STAGE[s] || "", go: "session" };
    if (openCount > 0) {
      return {
        title: `${openCount} question${openCount === 1 ? "" : "s"} for you`,
        text: "The agent asked — answer before the next round reads them.",
        go: "decisions",
      };
    }
    if (item.run) return { title: "Checks running", text: "A check run is working on this item." };
    const first = actions.find((a) => a.tone === "primary") || actions.find((a) => a.id === "request-changes");
    const hand = item.handoff && item.handoff.next ? ` The agent suggests: ${item.handoff.next}.` : "";
    return { title: "Your move", text: `${STAGE[s] || ""}${hand}`.trim(), action: first ? first.id : undefined };
  }

  /// Done/total of the stepper's nodes, for a card's progress bar.
  function progressOf(model) {
    const nodes = (model && model.nodes) || [];
    const done = nodes.filter((n) => n.state === "done").length;
    const cur = nodes.some((n) => n.state === "current") ? 0.5 : 0;
    return { done, total: nodes.length, pct: nodes.length ? Math.round(((done + cur) / nodes.length) * 100) : 0 };
  }

  /// The stepper's input, read off an item the way app.js does.
  function pipelineInput(item) {
    const m = meta(item);
    return {
      status: m.status,
      mode: m.mode || "full",
      reviewRound: m.reviewRound || 0,
      iteration: m.iteration || 1,
      prDraft: m.pr && m.pr.url ? !!m.pr.draft : null,
      reviewReturnStatus: m.review ? m.review.returnStatus : null,
      reviewRoundInFlight: m.status === "reviewing" && m.review ? m.review.round : 0,
    };
  }

  const prNumber = (pr) => pr.number || Number(String(pr.url || "").split("/").pop()) || 0;
  /// The desktop's PR model (wf-prs.js), which the phone page also loads.
  const wfPrs = () => (typeof module !== "undefined" && module.exports ? require("./wf-prs.js") : window);

  /// The item's PRs as the desktop lists them (`itemPrs` in wf-prs.js),
  /// each with its health reduced to chips.
  function itemPrs(item) {
    const P = wfPrs();
    const all = P.itemPrs(meta(item), item.prStack, item.prNames);
    const settled = (pr) => pr.state === "MERGED" || pr.state === "CLOSED";
    // The open ones first; a settled one's checks and conflicts ask nothing.
    return [...all.filter((pr) => !settled(pr)), ...all.filter(settled)].map((pr) => {
      const h = (!settled(pr) && pr.health) || {};
      return {
        url: pr.url,
        number: prNumber(pr),
        primary: pr.primary,
        repo: pr.repo,
        state: P.prStateLabel(pr) || "open",
        checks: h.checks || "",
        failing: h.failing || [],
        conflicts: h.mergeable === "conflicts",
        behind: !!h.behind,
        review: h.review || "",
        unanswered: pr.unanswered || 0,
        // Nothing left to do on it: the page folds these.
        over: settled(pr) && !pr.unanswered,
        error: (item.prErrors && item.prErrors[pr.url]) || "",
      };
    });
  }

  /// One card of the Workflows tab.
  function card(item, reasons) {
    const m = meta(item);
    const prs = itemPrs(item);
    const waves = item.waves && item.waves.waves && item.waves.waves.length ? item.waves.waves : null;
    return {
      item,
      key: keyOf(item),
      title: m.title || item.slug,
      project: item.project,
      status: m.status,
      reasons: reasons.map((r) => r.text),
      live: working(item),
      pr: prs[0] || null,
      prCount: prs.length,
      waves: waves ? { done: waves.filter((w) => w.state === "done").length, total: waves.length } : null,
      comments: item.openAnnotations || 0,
      since: m.updatedAt || 0,
    };
  }

  const matches = (item, reasons, q) => {
    if (!q) return true;
    const m = meta(item);
    const hay = [m.title, item.slug, item.project, m.branch, m.status, ...reasons.map((r) => r.text)]
      .join(" ")
      .toLowerCase();
    return q
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean)
      .every((w) => hay.includes(w));
  };

  /// The Workflows tab: `filter` ∈ needs | active | all, a free-text `query`.
  /// Returns counts per filter (before the query) and the sections to draw.
  function workflowList(items, { filter = "needs", query = "" } = {}, reasonsOf = () => []) {
    const rows = (items || []).map((item) => ({ item, reasons: reasonsOf(item) || [] }));
    const live = rows.filter((r) => !FINISHED.includes(meta(r.item).status));
    const needs = live.filter((r) => r.reasons.length);
    const active = live.filter((r) => !r.reasons.length);
    const finished = rows
      .filter((r) => FINISHED.includes(meta(r.item).status))
      .sort((a, b) => (meta(b.item).updatedAt || 0) - (meta(a.item).updatedAt || 0))
      .slice(0, 20);
    const counts = { needs: needs.length, active: live.length, all: rows.length };
    const q = String(query || "").trim();
    const pick = (list) => list.filter((r) => matches(r.item, r.reasons, q)).map((r) => card(r.item, r.reasons));
    // Sections by whose move it is: yours, an agent's at work, at rest.
    const sections = [];
    const add = (move, label, list) => {
      const cards = pick(list).map((c) => ({ ...c, move }));
      if (cards.length) sections.push({ id: move, move, label, cards });
    };
    add("you", "YOUR MOVE", needs);
    if (filter !== "needs") {
      add("them", "THEIR MOVE", active.filter((r) => working(r.item)));
      add("rest", "AT REST", active.filter((r) => !working(r.item)));
      if (filter === "all") add("finished", "FINISHED", finished);
    }
    return { counts, sections };
  }

  /// The documents this device may read for an item (`DEVICE_DOCS`).
  function itemDocs(item) {
    return DOCS.filter((d) => d.has(item)).map(({ name, label }) => ({ name, label }));
  }

  /// The item's check run, if any, as rows.
  function runRows(item) {
    const run = item && item.run;
    if (!run) return null;
    return {
      paused: !!run.paused,
      passes: (run.passes || []).map((p) => ({
        target: p.target,
        label: PASSES[p.target] ? PASSES[p.target].label : p.target,
        state: p.state || "queued",
        error: p.error || "",
      })),
      apply: (run.apply && run.apply.state) || "",
    };
  }

  /// The latest agent review round, as one line.
  function lastReview(item) {
    const r = item && item.lastAgentReview;
    if (!r) return null;
    return {
      label: `${PASSES[r.target] ? PASSES[r.target].label : "Review"} · round ${r.round}`,
      verdict: r.verdict || "",
      apply: r.apply === true ? "worth applying" : r.apply === false ? "nothing to apply" : "",
      reason: r.applyReason || "",
    };
  }

  /// Jev's picks on the open decisions (`item.jev.decisions`, already
  /// thresholded by the desktop), each matched to the option it names; a pick
  /// naming no option shows nowhere. Answered only by an explicit tap.
  function jevPicks(item, open) {
    const picks = (item && item.jev && item.jev.decisions) || {};
    const out = [];
    for (const d of open || []) {
      const p = picks[d.id];
      const o = p && (d.options || []).find((x) => x.key === p.label);
      if (o) out.push({ id: d.id, key: o.key, answer: o.label, pct: Math.round((Number(p.p) || 0) * 100) });
    }
    return out;
  }

  const api = {
    MAX_NOTE,
    PASSES,
    STAGE,
    wavesHold,
    devicePasses,
    launchPhase,
    itemActions,
    checkChoices,
    checkOp,
    changeOp,
    agentRow,
    nextStep,
    progressOf,
    pipelineInput,
    itemPrs,
    workflowList,
    itemDocs,
    runRows,
    lastReview,
    jevPicks,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  // One namespace: these names (itemPrs, STAGE…) are taken on the desktop.
  else window.RemoteWf = api;
})();
