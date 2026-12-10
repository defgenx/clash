// The next-step recommender — the pure half.
//
// One question, asked of every workflow item: of the buttons on its action
// bar, which one should the human press next, and why? Each stage has an
// ordered list of checks; the first one that fires wins (cheapest, most
// urgent first), and every check that did not fire is reported as what is
// already settled. The agents feed in through `**Next:**` (a reviewer round's
// last line, the executor's `handoff.md`), but only where clash's own checks
// are silent — an agent never outranks an unapplied review or an open
// comment.
//
// It only recommends an action whose button the bar actually rendered
// (`facts.available`), so the suggestion is always clickable and the gates
// stay owned by the bar. Contract: docs/workflows.md → Next-step assist.
(function () {
  "use strict";

  /// The `**Next:**` vocabulary. Mirrors `application::workflow::NEXT_ACTIONS`.
  const NEXT_ACTIONS = [
    "apply",
    "approve",
    "plan-review",
    "code-review",
    "deep-review",
    "drift",
    "answer-comments",
  ];

  /// Actions autopilot may start without a click: each one produces a report
  /// and decides nothing. An approval, a PR flip, a change request (whose note
  /// is the human's) and anything posted on GitHub always waits for a person.
  const AUTO_ACTIONS = new Set(["apply-review", "plan-review", "code-review", "drift"]);

  /// Has `target` had a round launched against the item's current iteration
  /// that has also finished? `meta.reviewMarks` says which iteration the
  /// latest launch read, the per-target tally says whether it landed. Items
  /// predating the marks count any past round as current: nagging every old
  /// item for a review it may well have had is worse than missing one.
  function reviewedThisIteration(item, target) {
    const meta = (item && item.meta) || {};
    const tally = ((item && item.reviewRounds) || {})[target] || 0;
    const mark = (meta.reviewMarks || {})[target];
    if (!mark) return tally > 0;
    return (mark.iteration || 0) === (meta.iteration || 0) && tally >= (mark.round || 0);
  }

  /// A `wf-waves.js` function, when the module is loaded.
  function wavesFn(name) {
    return typeof module !== "undefined" && module.exports
      ? require("./wf-waves.js")[name]
      : typeof window !== "undefined" && window[name];
  }

  /// The waves' bar state (`wf-waves.js`), when the module is loaded.
  function waveState(item) {
    const f = wavesFn("waveBarState");
    return f ? f(item) : null;
  }

  /// Does the item have waves that are not all signed off — or a waves.json
  /// nobody can read, which counts the same? Such an item never closes
  /// itself: the backend waits for every wave's sign-off.
  function wavesUnsigned(item) {
    const issue = wavesFn("wavesIssue");
    const summary = wavesFn("waveSummary");
    if (issue && issue(item)) return true;
    const s = summary ? summary(item) : null;
    return !!s && !s.allDone;
  }

  /// "Waves 2 and 3" (`wf-waves.js`), the ids as written when it is not loaded.
  function waveNames(ids) {
    const f =
      typeof module !== "undefined" && module.exports
        ? require("./wf-waves.js").waveList
        : typeof window !== "undefined" && window.waveList;
    return f ? f(ids) : ids.join(", ");
  }

  /// `repo#42` (`wf-prs.js`), the URL's number when it is not loaded.
  function prName(pr) {
    const f =
      typeof module !== "undefined" && module.exports
        ? require("./wf-prs.js").prChipLabel
        : typeof window !== "undefined" && window.prChipLabel;
    return f ? f(pr) : `#${pr.number || "?"}`;
  }

  /// The open PRs whose CI fails, and those that conflict with or are behind
  /// their base; `known` when any open PR has health recorded at all.
  function healthProblems(prs) {
    const live = (prs || []).filter(
      (p) => p.health && p.state !== "MERGED" && p.state !== "CLOSED"
    );
    return {
      known: live.length > 0,
      failing: live.filter((p) => p.health.checks === "fail"),
      stuck: live.filter((p) => p.health.mergeable === "conflicts" || p.health.behind),
    };
  }

  /// The change-request note that hands a red build to the next fix round.
  function ciNote(failing) {
    return failing
      .map((p) => {
        const names = (p.health.failing || []).join(", ");
        return `CI is failing on ${prName(p)}${names ? `: ${names}` : ""}. Fix the build.`;
      })
      .join("\n");
  }

  /// The note for PRs that conflict with, or are behind, their base.
  function rebaseNote(stuck) {
    return stuck
      .map((p) => {
        const head = p.headRef || `the branch of ${prName(p)}`;
        const base = p.baseRef || "its base";
        return p.health.mergeable === "conflicts"
          ? `Rebase ${head} onto ${base} and resolve the conflicts.`
          : `Rebase ${head} onto ${base} — ${prName(p)} is behind it.`;
      })
      .join("\n");
  }

  /// The agents' own recommendation, freshest source first: the latest
  /// judging round when it is about this stage's artifact, else the
  /// executor's hand-off. Unknown words were already dropped by the parser.
  function agentHint(item) {
    const r = item && item.lastAgentReview;
    const meta = (item && item.meta) || {};
    const stagePlan = meta.status === "plan-review";
    const fits = r && r.next && (stagePlan ? r.target === "plan" : r.target !== "plan");
    if (fits) return { next: r.next, reason: r.nextReason || "", from: `review round ${r.round}` };
    const h = item && item.handoff;
    if (h && h.next) return { next: h.next, reason: h.nextReason || "", from: "the agent's hand-off" };
    return null;
  }

  /// Jev's pick of the next step (already thresholded by the backend), as a
  /// hint ranked after the agents'. `jev` marks it: nothing Jev alone asked
  /// for ever starts on autopilot. docs/workflows.md → Jev.
  function jevHint(item) {
    const pick = item && item.jev && item.jev.next;
    if (!pick || !NEXT_ACTIONS.includes(pick.label)) return null;
    return { next: pick.label, reason: `${Math.round((pick.p || 0) * 100)}% sure`, from: "Jev", jev: true };
  }

  const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
  const ordinal = (n) => {
    const t = n % 100;
    const suf = t >= 11 && t <= 13 ? "th" : ["th", "st", "nd", "rd"][n % 10] || "th";
    return `${n}${suf}`;
  };

  /// How many review rounds of one target in a row may each ask for changes
  /// before the recommender stops proposing another. A review → fix → review
  /// cycle that has not converged by then needs a person's judgement, not a
  /// fourth round: without this cap a suggestion (and autopilot, which follows
  /// it) could circle the same item forever. The streak comes from the
  /// backend (`review_streaks`); a round that says its findings are not worth
  /// applying ends it, so a review that converges never hits the cap.
  const REVIEW_LOOP_LIMIT = 3;

  /// The ordered checks for `item`'s stage. Each is `{ id, fires, reason,
  /// settled, params? }` — `settled` is what the check reads as when it does
  /// not fire, shown under "why this one".
  function checks(item, facts) {
    const meta = item.meta || {};
    const st = meta.status;
    const pending = facts.pending || null;
    const prs = facts.prs || [];
    const hint = agentHint(item) || jevHint(item);
    const said = (what) => (hint && hint.next === what ? hint : null);
    // A check whose firing rests on Jev alone never runs on autopilot.
    const byJev = (what) => !!(said(what) && said(what).jev);
    const jev = item.jev || null;
    const because = (h, fallback) =>
      h ? `${h.from} recommends it${h.reason ? `: ${h.reason}` : ""}` : fallback;
    const streak = (t) => ((item.reviewStreaks || {})[t]) || 0;
    const looping = (t) => streak(t) >= REVIEW_LOOP_LIMIT;
    const loopReason = (t, what) =>
      `${plural(streak(t), `${what} round`, `${what} rounds`)} in a row each asked for changes — another one is unlikely to settle it. Read the latest findings and decide`;
    const loopSettled = (t, what) => `${what} paused: ${streak(t)} rounds in a row asked for changes`;
    // What the agent is doing *right now* (its session's live status), so the
    // suggestion says "it is waiting for you" instead of "it is working".
    const live = String(facts.agentStatus || "").toLowerCase();
    const agentLine = (who, fallback) =>
      live === "prompting"
        ? `The ${who} is waiting for you — a question or a permission is open in its session`
        : live === "waiting"
          ? `The ${who} finished its turn and is at its prompt — read what it said, or give it the next instruction`
          : fallback;
    // Its provider's usage limit stopped the round: another agent carries it on.
    const limitCheck = (who) => ({
      id: "continue-elsewhere",
      fires: !!facts.limit,
      reason: `The ${who} stopped on its usage limit — carry the round on with another agent`,
      settled: `the ${who} is not held by a usage limit`,
    });
    const open = item.openAnnotations || 0;
    const unanswered = prs.reduce((n, p) => n + (p.unanswered > 0 ? p.unanswered : 0), 0);
    const health = healthProblems(prs);
    const it = meta.iteration || 0;

    // The round that hits the cap is still worth applying — its findings are
    // real — but never without a click: it is the turn a loop would take.
    const pendingLoop = !!pending && looping(pending.target || "");
    // Jev confident the round is not worth a change round holds it back: the
    // round stays in Change requests for whoever disagrees.
    const vetoed =
      !!pending && !!jev && (jev.vetoed || []).includes(`${pending.target}:${pending.round}`);
    const applyCheck = {
      id: "apply-review",
      fires: !!pending && pending.apply !== false && !vetoed,
      reason: pending
        ? `Review round ${pending.round} came back with findings that are not applied yet` +
          (pendingLoop
            ? ` — the ${ordinal(streak(pending.target))} round in a row to ask for changes: read it before applying`
            : pending.applyReason
              ? ` — ${pending.applyReason}`
              : "")
        : "",
      settled: vetoed
        ? `Jev judges review round ${pending.round}'s findings not worth a change round — apply it from Change requests if you disagree`
        : "no review waiting to be applied",
      auto: !!pending && pending.apply === true && !pendingLoop,
    };
    // The executor's open questions come first: answering costs nothing, and
    // the answers ride into whatever round follows (an applied review
    // included). See docs/workflows.md → Decisions.
    const openDecisionCount = (item.decisions || []).filter((d) => d.status === "open").length;
    const decisionsCheck = {
      id: "decisions",
      fires: openDecisionCount > 0,
      reason: `The agent asked ${plural(openDecisionCount, "question", "questions")} only you can answer — the next round applies your answers`,
      settled: "no decision waiting on you",
    };

    switch (st) {
      case "draft":
        return [
          {
            id: "start-planning",
            fires: true,
            reason: "Nothing is planned yet — an agent explores the repo and writes plan.md",
          },
        ];
      case "planning":
      case "implementing":
        return [
          limitCheck("agent"),
          {
            id: "relaunch",
            fires: item.agentAlive === false && !item.agentResumable,
            reason: "The agent's session is gone — start a fresh one on the same phase",
            settled: "the agent is running",
          },
          {
            id: "open-session",
            fires: true,
            reason: item.agentResumable
              ? "The agent was stopped — resume its conversation where it left off"
              : agentLine("agent", "An agent is working — watch it, or answer its questions"),
          },
        ];
      case "reviewing":
        return [
          limitCheck("reviewer"),
          {
            id: "end-round",
            fires: item.agentAlive === false && !item.agentResumable,
            reason: "The reviewer's session is gone — end the round to unlock the item",
            settled: "the reviewer is running",
          },
          {
            id: "open-session",
            fires: true,
            reason: item.agentResumable
              ? "The reviewer was stopped — resume it, or end the round"
              : agentLine("reviewer", "A review round is running"),
          },
        ];
      case "changes-requested":
        return [
          {
            id: "launch-round",
            fires: true,
            reason: "Your change request is recorded, but no agent is applying it yet",
          },
        ];
      case "plan-review": {
        const issueFn = wavesFn("wavesIssue");
        const planIssue = issueFn ? issueFn(item) : null;
        return [
          decisionsCheck,
          applyCheck,
          {
            // The plan cannot be approved with an unreadable waves.json.
            id: "request-changes",
            fires: !!planIssue,
            reason: `waves.json can't be read (${planIssue}) — request changes so the planner repairs it`,
          },
          {
            id: "plan-review",
            fires: !reviewedThisIteration(item, "plan") && !looping("plan"),
            reason: because(
              said("plan-review"),
              it > 1
                ? "This revision of the plan has not been reviewed — the last round changed it"
                : "No agent has reviewed this plan yet — a plan is the cheapest place to catch a mistake"
            ),
            settled: looping("plan")
              ? loopSettled("plan", "plan review")
              : "the plan was reviewed at this iteration",
            auto: true,
          },
          {
            id: "approve-plan",
            fires: true,
            reason: looping("plan")
              ? loopReason("plan", "plan review")
              : because(
                  said("approve"),
                  "The plan was reviewed at this iteration and nothing is waiting on it"
                ),
          },
        ];
      }
    }

    if (!["diff-review", "pr-draft", "pr-ready"].includes(st)) return [];

    // A verdict round is a code review too: both count toward the loop.
    const codeLoop = looping("diff") || looping("self-review");
    const codeLoopTarget = looping("diff") ? "diff" : "self-review";
    // Jev rating the change risky asks for a deep review too.
    const jevDeep = !!(jev && jev.deep) && !said("deep-review");
    const deep = !!said("deep-review") || jevDeep;
    const jevRisk = jev && jev.risk != null ? ` (risk ${jev.risk.toFixed(1)} of 2)` : "";
    const lastDiff = meta.review && meta.review.target === "diff" ? meta.review : null;
    const neverDrift = !((item.reviewRounds || {}).drift > 0);
    // A waved item compares each wave with its part of the plan before the
    // wave is signed off, then the whole project once every wave is.
    const summaryFn = wavesFn("waveSummary");
    const wavesNow = item.waves && !item.waves.issue ? (summaryFn ? summaryFn(item) : null) : null;
    const inReview = (meta.waves && meta.waves.scope) || [];
    const driftScope = (item.docScopes || {}).drift || null;
    const waveDriftDue =
      !!wavesNow && inReview.length > 0 && !(driftScope && inReview.every((w) => (driftScope.waves || []).includes(w)));
    const finalDriftDue = !!wavesNow && wavesNow.allDone && !(driftScope && driftScope.whole);
    const code = [
      decisionsCheck,
      applyCheck,
      {
        id: "request-changes",
        fires: open > 0,
        reason: `${plural(open, "comment is", "comments are")} still open — they become the next fix round`,
        settled: "no open comments",
      },
      {
        id: "answer-comments",
        fires: unanswered > 0,
        reason: `${plural(unanswered, "PR thread is", "PR threads are")} waiting on an answer`,
        settled: "no PR thread waiting on you",
      },
      {
        // A red build is work for the executor, with the note written for it.
        // Never autopilot: the note is a change request, and that is the
        // human's to send.
        id: "request-changes",
        fires: health.failing.length > 0,
        reason: health.failing.length
          ? `CI is failing on ${health.failing
              .map((p) => {
                const names = (p.health.failing || []).join(", ");
                return `${prName(p)}${names ? ` — ${names}` : ""}`;
              })
              .join("; ")}`
          : "",
        settled: health.known ? "CI is not failing" : "",
        params: { prefill: ciNote(health.failing) },
      },
      {
        id: "request-changes",
        fires: health.stuck.length > 0,
        reason: health.stuck.length
          ? health.stuck
              .map((p) =>
                p.health.mergeable === "conflicts"
                  ? `${prName(p)} conflicts with its base`
                  : `${prName(p)} is behind its base`
              )
              .join("; ")
          : "",
        settled: health.known ? "no PR conflicts with or is behind its base" : "",
        params: { prefill: rebaseNote(health.stuck) },
      },
      {
        id: "code-review",
        // A verdict round is a code review too — a more thorough one.
        fires:
          !codeLoop &&
          !reviewedThisIteration(item, "diff") &&
          !reviewedThisIteration(item, "self-review"),
        reason: because(
          said("deep-review") || said("code-review"),
          it > 1
            ? "The code changed since its last review — the fix round has not been checked"
            : "No agent has reviewed this code yet"
        ),
        settled: codeLoop
          ? loopSettled(codeLoopTarget, "code review")
          : "the code was reviewed at this iteration",
        params: { depth: deep ? "deep" : "standard" },
        auto: true,
      },
      {
        // A standard round already ran at this iteration, but something said
        // the change warrants a deep one.
        id: "code-review",
        fires: !codeLoop && deep && !!lastDiff && lastDiff.depth !== "deep",
        reason: jevDeep
          ? `Jev rates the change risky${jevRisk} — its review should be a deep one`
          : because(said("deep-review"), ""),
        settled: "no deep review asked for",
        params: { depth: "deep" },
        auto: true,
        jev: jevDeep || byJev("deep-review"),
      },
      {
        id: "drift",
        fires:
          !!facts.hasPlan &&
          !looping("drift") &&
          // On a waved item the recorded scope says whether the waves in
          // review were compared, whatever ran earlier at this iteration.
          (finalDriftDue ||
            (wavesNow && waveDriftDue) ||
            (!reviewedThisIteration(item, "drift") && (wavesNow ? !!said("drift") : neverDrift || !!said("drift")))),
        reason: finalDriftDue
          ? "Every wave is signed off — compare the whole project with the plan: what fell between waves, what a later wave undid"
          : wavesNow && waveDriftDue
            ? `${waveNames(inReview)} ${inReview.length > 1 ? "have" : "has"} not been compared with ${
                inReview.length > 1 ? "their" : "its"
              } part of the plan yet`
            : because(
                said("drift"),
                "Nothing has compared the change with the plan yet — a diff can pass review and still build something else"
              ),
        settled: facts.hasPlan ? "the change was compared with the plan" : "no plan to compare against",
        auto: true,
        // Only the Jev-hinted branch rests on Jev: a never-compared change
        // or a wave due for comparison fires without it.
        jev: byJev("drift") && !finalDriftDue && !(wavesNow && waveDriftDue) && !(!wavesNow && neverDrift),
      },
    ];

    const settledReason = codeLoop
      ? loopReason(codeLoopTarget, "code review")
      : "Reviewed at this iteration, with nothing open or waiting";
    // A multi-wave item is approved wave by wave: once the round's waves are
    // reviewed, approving them (and starting the next) comes before anything
    // that finishes the item. The bar hides the item's own approvals while
    // waves remain, so these are what the walk lands on.
    const waves = waveState(item);
    const issueFn = wavesFn("wavesIssue");
    const issue = issueFn ? issueFn(item) : null;
    const signOff = waves && (waves.kind === "approve" || waves.kind === "approve-last");
    const waveChecks = waves
      ? [
          {
            id: "approve-waves",
            fires: !!signOff,
            reason: signOff
              ? waves.kind === "approve"
                ? `${waveNames(waves.review)} reviewed — sign ${waves.review.length > 1 ? "them" : "it"} off to seal the work and start the next waves`
                : `${waveNames(waves.review)} reviewed — the last ${waves.review.length > 1 ? "waves" : "wave"}: sign ${waves.review.length > 1 ? "them" : "it"} off, the item closes only once every wave is`
              : "",
            settled: "no wave waiting for sign-off",
          },
          {
            id: "start-waves",
            fires: waves.kind === "start",
            reason: `${waveNames(waves.ready)} ready to start`,
          },
        ]
      : issue
        ? [
            {
              // The item's approvals are held; repairing the file is the way on.
              id: "discuss",
              fires: true,
              reason: `waves.json can't be read (${issue}) — ask an agent to repair it, or move the item back to plan review`,
            },
          ]
        : [];
    if (st === "diff-review") {
      return [
        ...code,
        ...waveChecks,
        {
          id: "approve-pr-draft",
          fires: true,
          reason: because(said("approve"), `${settledReason} — move on to the PR`),
        },
        { id: "approve-done", fires: true, reason: because(said("approve"), settledReason) },
        { id: "create-pr", fires: true, reason: "Approved code still needs a PR to land" },
      ];
    }
    if (st === "pr-draft") {
      return [
        ...code,
        ...waveChecks,
        {
          id: "pr-is-ready",
          fires: true,
          reason: "The PR is already ready for review on GitHub — record it",
        },
        {
          id: "mark-ready",
          fires: true,
          reason: `${settledReason} — flip the draft to ready for review`,
        },
        { id: "attach-pr", fires: true, reason: "No PR is recorded for this item" },
        { id: "mark-done", fires: true, reason: "Nothing left to do here" },
      ];
    }
    return [
      ...code,
      ...waveChecks,
      {
        // The PR is in human hands now; an automated verdict on it is the
        // cheapest reviewer it will get. Never autopilot: it posts on GitHub.
        // Only after this iteration's code review: the verdict is how that
        // review ends on the PR, not a second reviewer racing it.
        id: "self-review",
        fires:
          !codeLoop &&
          reviewedThisIteration(item, "diff") &&
          !reviewedThisIteration(item, "self-review"),
        reason: "No verdict has been posted on the PR for this iteration",
        settled: "the PR has a verdict for this iteration",
      },
      {
        id: "open-prs",
        fires: true,
        reason: wavesUnsigned(item)
          ? "Waiting on merge — the item closes only once every wave is signed off"
          : "Waiting on merge — the item closes itself when the PR merges",
      },
    ];
  }

  /// The checks a check run answers, by the pass that answers them (the
  /// catalogue in `wf-checks.js`).
  const CHECK_PASS = {
    "plan-review": "review",
    "code-review": "review",
    drift: "drift",
    "answer-comments": "respond",
    "self-review": "self-review",
  };

  /// The recommendation for `item`, or null when the stage has nothing to
  /// recommend (a finished item). Two kinds:
  ///
  /// - `{ kind: "action", id, reason, auto, params, settled }` — press this
  ///   button of the bar;
  /// - `{ kind: "check", id, reason, passes, auto, settled }` — run these
  ///   checks. Every check pass that is due, not just the first: passes that
  ///   judge the same iteration belong in one run, so their findings become
  ///   one change round instead of one each. `id`/`reason` are the first's.
  ///
  /// `facts` carries what the action bar already knows:
  /// - `available` — Set of action ids the bar rendered;
  /// - `passes` — Set of check-run pass ids the stage allows; absent, checks
  ///   are recommended as buttons like any other action;
  /// - `pending` — `pendingReviewRound(item)`;
  /// - `prs` — `itemPrs(item.meta)`, whose `health` feeds the CI and
  ///   conflict checks (their `params.prefill` is the change request's note);
  /// - `hasPlan` — the item has a plan phase and a written plan;
  /// - `agentStatus` — the live status of the item's recorded session
  ///   (`Thinking`, `Prompting`, `Waiting`…), when one is listed;
  /// - `limit` — the usage limit that session stopped on (`usageLimit`).
  function wfNextStep(item, facts) {
    if (!item || !item.meta) return null;
    const available = (facts && facts.available) || new Set();
    const passes = (facts && facts.passes) || null;
    const settled = [];
    const list = checks(item, facts || {});
    const asPass = (c) => (passes && CHECK_PASS[c.id] && passes.has(CHECK_PASS[c.id]) ? CHECK_PASS[c.id] : null);
    for (let k = 0; k < list.length; k++) {
      const c = list[k];
      if (c.fires && asPass(c)) {
        const set = [];
        for (const d of list.slice(k)) {
          const pass = d.fires && asPass(d);
          if (!pass || set.some((p) => p.id === pass)) continue;
          set.push({
            id: pass,
            reason: d.reason,
            params: d.params || {},
            auto: !!d.auto && !d.jev && AUTO_ACTIONS.has(d.id),
          });
        }
        return {
          kind: "check",
          id: c.id,
          reason: c.reason,
          passes: set,
          auto: set.some((p) => p.auto),
          params: {},
          settled,
        };
      }
      if (c.fires && available.has(c.id)) {
        return {
          kind: "action",
          id: c.id,
          reason: c.reason,
          auto: !!c.auto && !c.jev && AUTO_ACTIONS.has(c.id),
          params: c.params || {},
          settled,
        };
      }
      if (!c.fires && c.settled) settled.push(c.settled);
    }
    return null;
  }

  /// Which existing explanations describe an older iteration than the item's
  /// current one — the ones worth refreshing alongside a plan-vs-changes
  /// round, so the three documents you read side by side agree. An
  /// explanation with no record predates the tracking and counts as stale; a
  /// running one is already being refreshed. `canExplain(target)` is the
  /// bar's own gate.
  function staleExplanations(item, canExplainFn) {
    const meta = (item && item.meta) || {};
    const it = meta.iteration || 0;
    const out = [];
    for (const [target, forms, label] of [
      ["explain-plan", item && item.planExplain, "plan explanation"],
      ["explain-diff", item && item.diffExplain, "changes explanation"],
    ]) {
      if (!(forms && (forms.md || forms.html))) continue;
      if (canExplainFn && !canExplainFn(target)) continue;
      const rec = ((item && item.explainers) || []).find((e) => e.target === target && !e.node);
      if (rec && rec.running) continue;
      if (rec && rec.finished && (rec.iteration || 0) === it) continue;
      out.push({ target, label });
    }
    return out;
  }

  const api = {
    REVIEW_LOOP_LIMIT,
    NEXT_ACTIONS,
    AUTO_ACTIONS,
    CHECK_PASS,
    wfNextStep,
    jevHint,
    reviewedThisIteration,
    staleExplanations,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
