// How far a workflow item moves on its own — the pure half.
//
// One dial per item (`meta.drive`), three positions: `guided` (every step is
// yours), `checks` (reviews run and are applied without a click), `auto`
// (also starts when nothing it waits on is open, and builds a plan its
// reviews agree on). Empty follows `workflows.assist`. Code is never approved
// for you. Contract: docs/workflows.md → Queue, dependencies and swarms.
(function () {
  "use strict";
  const node = typeof module !== "undefined" && module.exports;
  const deps = node ? { ...require("./wf-next.js"), ...require("./wf-waves.js") } : null;
  const dep = (name) => (deps ? deps[name] : typeof window !== "undefined" ? window[name] : undefined);

  /// The dial's positions, least first. Mirrors `workflow_queue::DRIVES`.
  const DRIVES = [
    { id: "guided", label: "Step by step", hint: "clash suggests the next step; every click is yours" },
    { id: "checks", label: "Reviews on their own", hint: "reviews run and their findings are applied without a click; approvals stay yours" },
    {
      id: "auto",
      label: "On its own",
      hint: "starts when its turn comes, reviews itself and builds a plan the reviews agree on; stops at code review",
    },
  ];

  const WORKING = ["planning", "implementing", "reviewing"];

  /// The drive an item runs on: its own, else what `workflows.assist` means.
  function driveOf(item, assist) {
    const own = ((item && item.meta) || {}).drive || "";
    if (DRIVES.some((d) => d.id === own)) return own;
    return assist === "autopilot" ? "checks" : "guided";
  }

  /// Does clash start this item's reviews without a click?
  function runsChecks(item, assist) {
    return driveOf(item, assist) !== "guided";
  }

  /// The prerequisite that can never finish (abandoned or gone), if any.
  function blockedBy(item) {
    return ((item && item.waitingOn) || []).find((p) => p.state !== "open") || null;
  }

  /// Is an agent busy on this item right now?
  function busy(item) {
    const st = ((item && item.meta) || {}).status;
    return !!item.run || (WORKING.includes(st) && item.agentAlive !== false);
  }

  /// A draft that clash will start itself, now or later.
  function queued(item, assist) {
    return ((item && item.meta) || {}).status === "draft" && driveOf(item, assist) === "auto";
  }

  /// The drafts to start now, oldest first: on `auto`, waiting on nothing,
  /// not already starting, and only as many as `limit` leaves free — every
  /// busy item counts, the ones you started included. `skip` holds the keys
  /// left out for now (a start that just failed): they take no one's turn.
  function dispatchPicks(items, { limit = 2, assist = "suggest", launching = new Set(), skip = new Set() } = {}) {
    const all = items || [];
    const key = (it) => `${it.project}/${it.slug}`;
    const taken = all.filter((it) => busy(it) || launching.has(key(it))).length;
    const free = Math.max(0, limit - taken);
    return all
      .filter((it) => queued(it, assist) && !(it.waitingOn || []).length && !busy(it))
      .filter((it) => !launching.has(key(it)) && !skip.has(key(it)))
      .sort((a, b) => (a.meta.createdAt || 0) - (b.meta.createdAt || 0) || key(a).localeCompare(key(b)))
      .slice(0, free);
  }

  /// Did the latest plan round say outright that the plan is ready to build:
  /// nothing worth applying *and* approval as its next step? A round that
  /// stops for a person also has nothing to apply, so `Apply: no` alone is
  /// not agreement.
  function planRoundAgrees(item) {
    const r = item && item.lastAgentReview;
    return !!r && r.target === "plan" && r.apply === false && r.next === "approve";
  }

  /// May clash approve this plan and start building it? Only on `auto`, when
  /// the recommender's own next step is the approval, an agent reviewed this
  /// very revision and agreed with it, and the reviews are not circling.
  /// Answers the waves the round starts (`null` on a plan without waves), or
  /// `null` for "no".
  function autoApproval(item, step, assist) {
    const meta = (item && item.meta) || {};
    if (driveOf(item, assist) !== "auto" || meta.status !== "plan-review" || item.run) return null;
    if (!step || step.kind !== "action" || step.id !== "approve-plan") return null;
    if (!dep("reviewedThisIteration")(item, "plan") || !planRoundAgrees(item)) return null;
    if (((item.reviewStreaks || {}).plan || 0) >= dep("REVIEW_LOOP_LIMIT")) return null;
    if (dep("wavesIssue")(item)) return null;
    if (dep("waveBoard")(item) && !dep("waveSummary")(item).allDone) {
      const waves = dep("defaultWavePick")(item);
      return waves.length ? { waves } : null;
    }
    return { waves: null };
  }

  const names = (list) => list.map((p) => p.title || p.key).join(", ");

  /// What a draft is waiting for, in one line; `null` when it waits on nothing
  /// clash knows of. `tone`: `blocked` needs you, `waits` and `queued` do not.
  function queueLine(item, assist) {
    const stuck = blockedBy(item);
    if (stuck) {
      const why = stuck.state === "abandoned" ? "was abandoned" : "no longer exists";
      return { tone: "blocked", text: `Blocked — ${stuck.title || stuck.key} ${why}` };
    }
    const waits = (item && item.waitingOn) || [];
    if (waits.length) return { tone: "waits", text: `Waits on ${names(waits)}` };
    if (queued(item, assist)) return { tone: "queued", text: "Starts on its own when a slot is free" };
    return null;
  }

  /// The items `item` may wait on, for the Settings picker: every other open
  /// item, same project first, each `{ key, label, checked }`. One it names
  /// that no longer exists comes first, `gone`, so it can be unticked.
  function afterChoices(item, items) {
    const own = `${item.project}/${item.slug}`;
    const picked = new Set(((item.meta || {}).after) || []);
    const known = new Set((items || []).map((it) => `${it.project}/${it.slug}`));
    const gone = [...picked]
      .filter((k) => !known.has(k))
      .map((k) => ({ key: k, label: `${k} — no longer exists`, same: true, checked: true, gone: true }));
    const rows = (items || [])
      .filter((it) => `${it.project}/${it.slug}` !== own)
      .filter((it) => picked.has(`${it.project}/${it.slug}`) || !["done", "abandoned"].includes(it.meta.status))
      .map((it) => ({
        key: `${it.project}/${it.slug}`,
        label: it.project === item.project ? it.meta.title || it.slug : `${it.meta.title || it.slug} · ${it.project}`,
        same: it.project === item.project,
        checked: picked.has(`${it.project}/${it.slug}`),
      }))
      .sort((a, b) => Number(b.same) - Number(a.same) || a.label.localeCompare(b.label));
    return gone.concat(rows);
  }

  /// The swarm dialog's rows as a request, or `{ error }`: a goal, at least
  /// two titled parts, no two items with one name. Mirrors `check_swarm`.
  function swarmRequest({ goal, brief, parts, last }) {
    const tidy = (s) => String(s || "").split(/\s+/).filter(Boolean).join(" ");
    const g = tidy(goal);
    if (!g) return { error: "Say what the swarm is for" };
    const rows = (parts || [])
      .map((p) => ({ title: tidy(p.title), description: String(p.description || "").trim() }))
      .filter((p) => p.title || p.description);
    if (rows.some((p) => !p.title)) return { error: "Every part needs a title" };
    if (rows.length < 2) return { error: "A swarm needs at least two parts" };
    const end = last && tidy(last.title) ? { title: tidy(last.title), description: String(last.description || "").trim() } : null;
    const seen = new Set();
    for (const p of rows.concat(end ? [end] : [])) {
      const k = p.title.toLowerCase();
      if (seen.has(k)) return { error: `Two items are named "${p.title}"` };
      seen.add(k);
    }
    return { goal: g, brief: String(brief || "").trim(), parts: rows, last: end };
  }

  const api = {
    DRIVES,
    driveOf,
    runsChecks,
    blockedBy,
    queued,
    dispatchPicks,
    autoApproval,
    queueLine,
    afterChoices,
    swarmRequest,
  };
  if (node) module.exports = api;
  else Object.assign(window, api);
})();
