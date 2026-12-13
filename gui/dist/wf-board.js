// The workflow board — the pure half.
//
// Every item across projects as a kanban: which lane it is in, what each card
// says (stage, how long ago it moved, PRs, waves, comments) and — the point of
// the board — which items wait on you. "Needs you" is the inbox's rule
// (attention.js): parked on your decision, its agent gone, or PR threads
// waiting on your answer, so the board and the inbox never disagree about
// what is yours to do. The board itself is drawn in app.js
// (`renderWorkflowBoard`).
(function () {
  "use strict";
  const pipe = () => (typeof module !== "undefined" && module.exports ? require("./wf-pipeline.js") : window);
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);

  const node = typeof module !== "undefined" && module.exports;
  const deps = node
    ? { ...require("./wf-prs.js"), ...require("./wf-waves.js"), ...require("./wf-jev.js"), ...require("./wf-queue.js") }
    : null;
  const dep = (name) => (deps ? deps[name] : typeof window !== "undefined" ? window[name] : undefined);

  /// The lanes, in pipeline order. `kind` colours a lane: `you` (it waits on
  /// a person), `agent` (an agent works it), `pr`, `done`.
  const BOARD_LANES = [
    // Drafts that start on their own or wait on other items (`laneOf`).
    { id: "queue", label: "Queued", kind: "queue", statuses: [] },
    { id: "planning", label: "Planning", kind: "agent", statuses: ["draft", "planning"] },
    { id: "plan-review", label: "Plan review", kind: "you", statuses: ["plan-review"] },
    // A review round is in flight like an implementation: an agent has it.
    { id: "building", label: "In progress", kind: "agent", statuses: ["changes-requested", "implementing", "reviewing"] },
    { id: "code-review", label: "Code review", kind: "you", statuses: ["diff-review"] },
    { id: "pr", label: "Pull request", kind: "pr", statuses: ["pr-draft", "pr-ready"] },
    { id: "done", label: "Done", kind: "done", statuses: ["done", "abandoned"] },
  ];

  /// How many finished cards the Done lane shows before "Show all".
  const DONE_SHOWN = 8;

  // WorkflowStatus::needs_attention — the inbox's list (attention.js). Not
  // `pr-ready`: that stage waits on reviewers and the merge, not on you.
  const WORKING = ["planning", "implementing", "reviewing"];

  const STAGE = {
    draft: "Draft",
    planning: "Planning",
    "plan-review": "Plan review",
    "changes-requested": "Changes queued",
    implementing: "Implementing",
    reviewing: "Reviewing",
    "diff-review": "Code review",
    "pr-draft": "PR draft",
    "pr-ready": "PR ready",
    done: "Done",
    abandoned: "Abandoned",
  };

  const ago = (ms, now) => words().agoWords(ms, now);

  /// What one card says. `needs` is why it waits on you (most urgent first),
  /// empty when it does not.
  function boardCard(item, now = Date.now(), assist = "suggest") {
    const meta = item.meta || {};
    const st = meta.status;
    const wait = st === "draft" ? dep("queueLine")(item, assist) : null;
    const drive = dep("driveOf")(item, assist);
    const cards = item.board || [];
    const prs = dep("itemPrs")(meta, item.prStack, item.prNames);
    const settled = (p) => p.state === "MERGED" || p.state === "CLOSED";
    const unanswered = prs.reduce((n, p) => n + (p.unanswered > 0 ? p.unanswered : 0), 0);
    const needs = [];
    // A finished item asks nothing of you: its old PR threads are history.
    const finished = st === "done" || st === "abandoned";
    if (!finished && item.agentAlive === false && !item.agentResumable) needs.push("agent gone");
    if (pipe().WF_DECISION_STATUSES.includes(st) && !item.run) needs.push("your decision");
    if (st === "changes-requested") needs.push("launch the fix round");
    if (wait && wait.tone === "blocked") needs.push("blocked");
    if (!finished && unanswered) needs.push(`${unanswered} PR thread${unanswered === 1 ? "" : "s"}`);
    const w = dep("waveSummary") ? dep("waveSummary")(item) : null;
    // Only what Jev is sure of reaches the board; the item's strip has the rest.
    const jv = item.jev && dep("jevView") ? dep("jevView")(item) : null;
    const jevBits = jv
      ? jv.rows.filter((r) => (r.id === "next" && r.sure) || (r.id === "risk" && r.value === "risky")).map((r) => (r.id === "next" ? `${r.value} ${r.pct}` : "risky"))
      : [];
    const working = WORKING.includes(st) && item.agentAlive !== false;
    return {
      key: `${item.project}/${item.slug}`,
      // Whose move the card is on: what needs you is yours, a working agent's theirs.
      move: needs.length ? "you" : working ? "them" : "rest",
      title: meta.title || item.slug,
      project: item.project,
      status: st,
      stage: STAGE[st] || st,
      iteration: meta.iteration || 1,
      needs,
      working,
      gone: item.agentAlive === false,
      running: !!item.run,
      comments: item.openAnnotations || 0,
      prs: prs.length
        ? {
            total: prs.length,
            open: prs.filter((p) => !settled(p)).length,
            merged: prs.filter((p) => p.state === "MERGED").length,
            drafts: prs.filter((p) => p.draft && !settled(p)).length,
          }
        : null,
      waves: w ? { done: w.done.length, total: w.total, text: w.text } : null,
      jev: jevBits.length ? jevBits.join(" · ") : null,
      // What a draft waits for, and whether it sits in the Queued lane.
      wait,
      queued: !!wait,
      // How far it moves on its own, when further than step by step.
      drive: !finished && drive !== "guided" ? drive : null,
      swarm: meta.swarm || null,
      // Its agent's own task board: cards done of all.
      board: cards.length ? { done: cards.filter((c) => c.status === "done").length, total: cards.length } : null,
      updated: meta.updatedAt || meta.createdAt || 0,
      ago: ago(meta.updatedAt || meta.createdAt || 0, now),
    };
  }

  function matches(item, q) {
    if (!q) return true;
    const meta = item.meta || {};
    const hay = [meta.title, item.slug, item.project, meta.branch, meta.ticket, meta.swarm]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
    return q
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean)
      .every((w) => hay.includes(w));
  }

  /// The whole board for `items`:
  /// - `balance`: `{ you, them, oldest }`, cards on your move against the
  ///   agents', and since when the oldest of yours waits;
  /// - `summary`: `{ needsYou, working, inPr, done, total }` over what the
  ///   filters keep (the header's counts);
  /// - `projects`: `[{ name, count }]`, every project, most items first;
  /// - `lanes`: `[{ id, label, kind, count, cards, hidden }]` — a lane's cards
  ///   put what needs you first, then the most recently moved; the Done lane
  ///   keeps its latest `DONE_SHOWN` unless `showDone`, and says how many it
  ///   left out (`hidden`).
  /// `filter` is `{ project, query, showDone, assist }`; `assist` is the
  /// `workflows.assist` setting, which an item without a drive follows.
  /// The lane a card sits in: a draft is Queued when it waits for something.
  function laneOf(card) {
    if (card.status === "draft") return card.queued ? "queue" : "planning";
    return (BOARD_LANES.find((l) => l.statuses.includes(card.status)) || {}).id;
  }

  function boardModel(items, { project = null, query = "", showDone = false, assist = "suggest" } = {}, now = Date.now()) {
    const all = items || [];
    const counts = new Map();
    for (const it of all) counts.set(it.project, (counts.get(it.project) || 0) + 1);
    const projects = [...counts]
      .map(([name, count]) => ({ name, count }))
      .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
    const kept = all.filter((it) => (!project || it.project === project) && matches(it, query.trim()));
    const cards = kept.map((it) => boardCard(it, now, assist));
    const lanes = BOARD_LANES.map((l) => {
      let list = cards
        .filter((c) => laneOf(c) === l.id)
        .sort((a, b) => Number(b.needs.length > 0) - Number(a.needs.length > 0) || b.updated - a.updated);
      const count = list.length;
      let hidden = 0;
      if (l.id === "done" && !showDone && count > DONE_SHOWN) {
        hidden = count - DONE_SHOWN;
        list = list.slice(0, DONE_SHOWN);
      }
      return { id: l.id, label: l.label, kind: l.kind, count, cards: list, hidden };
    });
    const lane = (id) => lanes.find((l) => l.id === id);
    const yours = cards.filter((c) => c.move === "you");
    return {
      // The header's balance (status-info.js `balanceOf`'s shape).
      balance: {
        you: yours.length,
        them: cards.filter((c) => c.move === "them").length,
        oldest: yours.reduce((m, c) => (c.updated && (!m || c.updated < m) ? c.updated : m), 0),
      },
      summary: {
        needsYou: cards.filter((c) => c.needs.length).length,
        working: cards.filter((c) => c.working).length,
        inPr: lane("pr").count,
        done: lane("done").count,
        total: cards.length,
      },
      projects,
      lanes,
    };
  }

  const api = { BOARD_LANES, DONE_SHOWN, boardCard, boardModel, laneOf };
  if (node) module.exports = api;
  else Object.assign(window, api);
})();
