// Pure model of the ◉ Keepers view: a keeper's state from its session row,
// its wakes and calls as lines, and the editor's wake drafts. No DOM here:
// app.js renders it, gui/tests/keepers.test.js exercises it. The rules are
// the backend's (`application::keeper`); the contract is docs/keepers.md.
(function () {
  "use strict";
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);
  /// Mirrors `SignalKind` / `signal_label` in src/application/keeper.rs (a
  /// test reads that file to keep the two in step).
  const KEEPER_SIGNALS = [
    { id: "handback", label: "an agent hands an item back" },
    { id: "ci-failing", label: "a PR's checks fail" },
    { id: "new-threads", label: "a PR gets unanswered threads" },
    { id: "new-decisions", label: "an item gets open decisions" },
    { id: "session-errored", label: "a session errors" },
  ];

  /// clash's own autonomy levels, safest first — mirrors `Autonomy` in
  /// src/application/autonomy.rs (a test reads it). What each one means on a
  /// given agent CLI comes from the backend (`keeper_harness_options`).
  const KEEPER_AUTONOMY = [
    { id: "look", label: "Look only", short: "Look", detail: "Reads and reports; changes nothing without asking." },
    { id: "ask", label: "Ask first", short: "Ask", detail: "Stops before every change and waits for you — it shows in the Inbox." },
    { id: "edits", label: "Edit files", short: "Edits", detail: "Edits files on its own, asks before running commands." },
    { id: "auto", label: "Auto", short: "Auto", detail: "Works on its own and never asks you, nor do the sessions it starts; the agent's safety checks block risky actions." },
    { id: "full", label: "No checks", short: "Full", detail: "No checks at all. Only in a sandbox." },
  ];

  /// The stored level, reading the keeper's former `permission` values.
  function autonomyOf(k) {
    const v = String((k && (k.autonomy || k.permission)) || "").trim();
    if (v === "plan") return "look";
    return KEEPER_AUTONOMY.some((a) => a.id === v) ? v : "ask";
  }

  /// Interval presets, in minutes — every free-typed number used to be a way
  /// to save a keeper that polls every minute.
  const EVERY_PRESETS = [10, 15, 30, 60, 120, 240, 480, 720, 1440];
  const SLACK_PRESETS = [10, 15, 30, 60, 120, 240];
  const DAILY_LIMITS = [0, 5, 10, 24, 50, 100];
  const SLEEP_PRESETS = [0, 5, 10, 20, 30, 60, 120];
  /// How often a GitHub or tracker wake is polled, in minutes (1–60).
  const POLL_PRESETS = [1, 2, 5, 10, 15, 30, 60];
  const POLLED_KINDS = ["github", "github-notifications", "tracker"];
  /// Calls a keeper keeps; 0 = the shared `keepers.keep_calls` (50–1000).
  const KEEP_PRESETS = [0, 50, 100, 200, 500, 1000];
  /// When an idle keeper is stashed, in the overview's words.
  function keeperSleepWords(settings) {
    if (!settings.sleepAfter) return "never stashed";
    return settings.stashWhenDone ? "stashed when its run is over" : `stashed after ${settings.sleepAfter} min idle`;
  }

  /// `keepers.page_size` choices (5–100 in the schema).
  const PAGE_PRESETS = [10, 20, 50, 100];

  function minutesLabel(m) {
    if (!m) return "never";
    if (m % 1440 === 0) return m === 1440 ? "day" : `${m / 1440} days`;
    if (m % 60 === 0) return m === 60 ? "hour" : `${m / 60} hours`;
    return `${m} minutes`;
  }

  /// Hook events a keeper can wake on — mirrors `HOOK_EVENTS` in
  /// src/application/keeper_bus.rs (a test reads it).
  const KEEPER_HOOK_EVENTS = [
    { id: "stop", label: "finishes a turn" },
    { id: "tool-failed", label: "has a tool fail" },
    { id: "permission", label: "asks for permission" },
    { id: "session-end", label: "ends" },
    { id: "session-start", label: "starts" },
  ];
  /// The tools a tool-failed wake may name; "" = any tool.
  const HOOK_TOOLS = ["", "Bash", "Edit", "Write", "MultiEdit", "Read", "Grep", "Glob", "WebFetch", "WebSearch", "Task", "NotebookEdit"];

  /// Who may call a keeper besides you and its own wakes — mirrors `ACCEPTS`
  /// in keeper_bus.rs.
  const KEEPER_ACCEPTS = [
    { id: "sessions", label: "Any session", detail: "any agent session clash runs" },
    { id: "workflow", label: "Workflow agents", detail: "the agents working a workflow item" },
    { id: "keepers", label: "Other keepers", detail: "at most 3 hops, so keepers cannot loop" },
  ];
  /// Which sessions a keeper may type a follow-up into.
  const KEEPER_TELL = [
    { id: "", label: "No session", detail: "It answers callers through its replies only." },
    { id: "callers", label: "Its callers", detail: "Sessions that called it in the last day." },
    { id: "any", label: "Any session", detail: "Any session that is not a keeper — never onto a pending approval." },
  ];
  const STARTS_PRESETS = [1, 3, 5, 10, 20];

  /// The editor's wake kinds, in its menu's order. `outside` = something
  /// beyond this machine fires it (docs/keepers.md → From outside).
  /// `detail` is the one line the editor shows under a wake: when it fires.
  const KEEPER_KINDS = [
    { id: "daily", label: "At a time", detail: "Fires at that time on the days you pick. A time missed while clash was closed is skipped, not caught up." },
    { id: "every", label: "Every…", detail: "Fires again that long after its last call." },
    { id: "signal", label: "When clash sees…", detail: "Fires when something changes on your workflow items, or a session errors. What happened is added to the call." },
    { id: "hook", label: "When a session…", detail: "Fires when another Claude Code session does this — at most once per session every 5 minutes." },
    { id: "github", label: "On a GitHub comment", outside: true, detail: "Fires when someone comments `/keeper <its id> …` on an issue or PR of these repositories — clash looks as often as you pick. The answer is posted under that comment." },
    { id: "github-notifications", label: "On a GitHub notification", outside: true, detail: "Reads your GitHub notifications through gh, as often as you pick, and fires for each new or updated one of the reasons and repositories you pick. Nothing is marked read; the answer goes where its answers go." },
    { id: "tracker", label: "On a tracker label", outside: true, detail: "Fires when a ticket gets this label — clash looks as often as you pick. The answer is posted on the ticket." },
    { id: "slack", label: "Check Slack every…", outside: true, detail: "Every so often it reads Slack with its own Slack tools: what the GitHub, Linear or Jira apps sent you (read only, never answered), and messages meant for it in these channels, answered in their threads." },
    { id: "webhook", label: "On a webhook", outside: true, detail: "Fires when another service sends it a signed request. Its address and secret are on its page once saved." },
  ];

  /// The Slack apps whose messages to you a Slack check can read — mirrors
  /// `SLACK_APPS` in src/application/keeper.rs (a test reads it).
  const KEEPER_SLACK_APPS = [
    { id: "github", label: "GitHub" },
    { id: "linear", label: "Linear" },
    { id: "jira", label: "Jira" },
  ];

  /// GitHub's notification reasons — mirrors `NOTIFICATION_REASONS` in
  /// src/application/keeper_ingress.rs (a test reads it). `common` ones are
  /// the editor's choices; a stored other one is shown too.
  const KEEPER_NOTIFICATION_REASONS = [
    { id: "review_requested", label: "Review requested", common: true },
    { id: "mention", label: "Mentioned", common: true },
    { id: "team_mention", label: "Team mentioned", common: true },
    { id: "assign", label: "Assigned", common: true },
    { id: "author", label: "Your threads", common: true },
    { id: "ci_activity", label: "CI", common: true },
    { id: "approval_requested", label: "Deploy approval" },
    { id: "comment", label: "Commented" },
    { id: "invitation", label: "Invitation" },
    { id: "manual", label: "Subscribed" },
    { id: "member_feature_requested", label: "Feature request" },
    { id: "security_advisory_credit", label: "Advisory credit" },
    { id: "security_alert", label: "Security alert" },
    { id: "state_change", label: "State changed" },
    { id: "subscribed", label: "Watching" },
  ];

  /// The reasons the editor offers for `picked`: the common ones, then any picked other.
  function notificationReasonChoices(picked) {
    return KEEPER_NOTIFICATION_REASONS.filter((r) => r.common || (picked || []).includes(r.id));
  }

  const KEEPER_DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
  const WEEKDAYS = KEEPER_DAYS.slice(0, 5);

  /// The day sets the editor names, and which one `days` is (none: picked).
  const DAY_PRESETS = [
    { id: "weekdays", label: "Weekdays", days: WEEKDAYS },
    { id: "every", label: "Every day", days: KEEPER_DAYS },
    { id: "weekend", label: "Weekend", days: ["sat", "sun"] },
  ];
  function dayPresetOf(days) {
    const set = new Set(days || []);
    const p = DAY_PRESETS.find((x) => x.days.length === set.size && x.days.every((d) => set.has(d)));
    return p ? p.id : "";
  }

  /// `HH:MM` as hour and minute; anything else reads as 09:00.
  function timeOf(at) {
    const m = /^(\d{1,2}):(\d{2})$/.exec(String(at || "").trim());
    const h = m ? Number(m[1]) : 9;
    const min = m ? Number(m[2]) : 0;
    return h < 24 && min < 60 ? { h, m: min } : { h: 9, m: 0 };
  }
  const pad2 = (n) => String(n).padStart(2, "0");

  /// The time picker's cells: 24 hours and the minutes in fives, plus the
  /// current minute when it is not one of them.
  function timeGrid(at) {
    const t = timeOf(at);
    const mins = Array.from({ length: 12 }, (_, i) => i * 5);
    if (!mins.includes(t.m)) mins.push(t.m);
    mins.sort((a, b) => a - b);
    return {
      label: `${pad2(t.h)}:${pad2(t.m)}`,
      hours: Array.from({ length: 24 }, (_, h) => ({ v: h, label: pad2(h), on: h === t.h })),
      minutes: mins.map((m) => ({ v: m, label: `:${pad2(m)}`, on: m === t.m })),
    };
  }

  /// `at` with its hour or minute replaced.
  function withTime(at, part, value) {
    const t = timeOf(at);
    if (part === "h") t.h = value;
    else t.m = value;
    return `${pad2(t.h)}:${pad2(t.m)}`;
  }

  /// Where a keeper stands. `row` is its session row, if the list has one.
  /// Where a keeper stands. Its latest run says more than its session's
  /// status: a turn can be silent for a while and still going, and a keeper
  /// at its prompt has *finished*, *failed* or been *stopped* — never just
  /// "idle". The same rule as `state_label` in application/keeper.rs.
  function keeperState(view, row, enabled) {
    const pending = (view.calls || []).some((c) => c.state === "pending");
    const rs = keeperRunStatus(keeperLatestRun(view), row);
    if (!enabled) return { id: "off", label: "keepers are off", cls: "" };
    if (view.keeper.paused) return { id: "paused", label: "paused", cls: "wf-changes" };
    if (!row || !row.is_running)
      return pending
        ? { id: "waking", label: "waking up", cls: "wf-active" }
        : { id: "asleep", label: "asleep", cls: "" };
    if (row.status === "Prompting") return { id: "blocked", label: "waiting for you", cls: "wf-changes" };
    if (rs === "working" || row.status !== "Waiting") return { id: "working", label: "working", cls: "wf-review" };
    if (pending) return { id: "due", label: "call due", cls: "wf-active" };
    if (rs === "finished") return { id: "finished", label: "finished", cls: "wf-done" };
    if (rs === "failed") return { id: "failed", label: "failed", cls: "wf-failed" };
    if (rs === "stopped") return { id: "stopped", label: "stopped", cls: "" };
    return { id: "idle", label: "awake, idle", cls: "wf-done" };
  }

  // ── Runs (docs/keepers.md → Following a keeper) ─────────────────

  function keeperLatestRun(view) {
    const runs = (view && view.runs) || [];
    return runs.length ? runs[runs.length - 1] : null;
  }

  /// A run's standing with its session's liveness: a working run whose
  /// session is gone stopped. `run_status` in application/activity.rs.
  function keeperRunStatus(run, row) {
    if (!run) return "";
    if (run.end === "working") return row && row.is_running ? "working" : "stopped";
    return run.end;
  }

  const RUN_LOOK = {
    working: { glyph: "◐", label: "Working" },
    finished: { glyph: "✓", label: "Finished" },
    failed: { glyph: "✗", label: "Failed" },
    stopped: { glyph: "■", label: "Stopped" },
  };

  /// `21 s`, `4 min`, `2 h 5 min`.
  function runDuration(ms) {
    const s = Math.max(0, Math.round(ms / 1000));
    if (s < 60) return `${s} s`;
    const m = Math.round(s / 60);
    if (m < 60) return `${m} min`;
    return `${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
  }

  const firstLine = (t) => String(t || "").trim().split("\n")[0].trim();
  /// An answer's first line as plain words: no emphasis, heading or list
  /// marks — `plain_line` in application/activity.rs.
  const plainLine = (t) =>
    firstLine(t)
      .replace(/^(#+|[-*+]|\d+\.)\s+/, "")
      .replace(/(\*\*|__)(.+?)\1/g, "$2")
      .trim();

  /// What to try after a failure, in a line.
  function runFailHint(error) {
    if (/limit|quota|rate/i.test(error || "")) return "It runs again at its next wake; call it again once the limit resets.";
    return "Open its session to see what went wrong.";
  }

  /// One run as the page shows it: how it stands, what asked for it, what it
  /// is doing or how it ended, its steps (the current one marked), its plan,
  /// its answer or its error. `calls` are the view's, to name what woke it.
  /// `outcome` is the run's entry of `view.outcomes` (keeperOutcomeOf): a
  /// run that is over reads as what it achieved.
  function keeperRunView(run, row, calls, now, outcome) {
    const status = keeperRunStatus(run, row);
    const look = RUN_LOOK[status] || RUN_LOOK.stopped;
    const call = (calls || []).find((c) => c.id === run.callId) || null;
    const steps = run.steps || [];
    const working = status === "working";
    const current = working ? steps[steps.length - 1] || null : null;
    const todos = run.todos || [];
    const done = todos.filter((t) => t.state === "done").length;
    const took = run.endedAt > run.startedAt ? runDuration(run.endedAt - run.startedAt) : "";
    const line = working
      ? current
        ? `${current.doing} ${current.what}`.trim()
        : "Starting…"
      : outcome && outcome.line
        ? outcome.line
        : status === "finished"
        ? plainLine(run.answer) || "Finished without a word"
        : status === "failed"
          ? run.error || "It could not go on"
          : "Stopped before it finished";
    return {
      status,
      glyph: look.glyph,
      label: look.label,
      callId: run.callId || "",
      woke: call ? (call.reason ? call.reason : SOURCES[call.source] || call.source || "a call") : "you, in its terminal",
      asked: call ? call.text : firstLine(run.prompt),
      line,
      when: working ? `for ${runDuration(now - run.startedAt)}` : `${ago(run.endedAt, now)}${took ? ` · took ${took}` : ""}`,
      startedAt: run.startedAt,
      endedAt: run.endedAt,
      current,
      steps: steps.map((st, i) => ({
        ...st,
        text: `${working && i === steps.length - 1 ? st.doing : st.done} ${st.what}`.trim(),
        current: working && i === steps.length - 1,
        offset: run.startedAt && st.at ? `+${runDuration(st.at - run.startedAt)}` : "",
      })),
      skipped: run.skipped || 0,
      todos,
      plan: todos.length ? `${done} of ${todos.length} done` : "",
      answer: status === "finished" ? run.answer || "" : "",
      error: status === "failed" ? run.error || "" : "",
      hint: status === "failed" ? runFailHint(run.error) : "",
      files: run.files || [],
      started: run.started || [],
      tools: run.tools || 0,
      results: ((outcome && outcome.results) || []).map(resultView),
      reported: !!(outcome && outcome.reported),
      summary: (outcome && outcome.summary) || "",
    };
  }

  // ── What a run did (docs/keepers.md → What a run did) ───────────
  //
  // `view.outcomes` is built by the backend (application::keeper_report):
  // per run, the things it acted on and how each went. Every string in it
  // is plain text — never set as markup.

  const RESULT_KINDS = { pr: "⌥", issue: "◇", branch: "⑂", file: "▤", message: "✉", session: "▸", note: "·" };
  const RESULT_LOOK = {
    ok: { glyph: "✓", label: "done" },
    attention: { glyph: "!", label: "needs you" },
    failed: { glyph: "✗", label: "failed" },
    working: { glyph: "◐", label: "in progress" },
  };

  /// The outcome of `run`: the one its start time names.
  function keeperOutcomeOf(view, run) {
    if (!run) return null;
    return ((view && view.outcomes) || []).find((o) => o.startedAt === run.startedAt) || null;
  }

  /// One result as a card shows it. The detail line is how its session
  /// stands when it has one — that is the news — else the keeper's words.
  function resultView(r) {
    const look = RESULT_LOOK[r.outcome] || RESULT_LOOK.ok;
    return {
      kind: r.kind || "note",
      kindGlyph: RESULT_KINDS[r.kind] || RESULT_KINDS.note,
      ref: r.ref || "",
      title: r.title || "",
      url: /^https?:\/\//.test(r.url || "") ? r.url : "",
      did: r.did || "",
      outcome: RESULT_LOOK[r.outcome] ? r.outcome : "ok",
      glyph: look.glyph,
      badge: look.label,
      summary: r.summary || "",
      session: r.session || "",
      sessionId: r.sessionId || "",
      sessionLine: r.sessionLine || "",
      links: (r.links || []).filter((l) => /^https?:\/\//.test(l.url || "")),
    };
  }

  /// One result (`resultView`) as its card, for the desktop and the phone
  /// alike. `el(tag, cls, text)` is the page's element factory; every field
  /// is set as text. `o`: `compact` (the calls feed's one-line form),
  /// `ring` (the session's status-ring class), `openUrl(url)`, and
  /// `openSession` / `sessionTitle` (no `openSession`: it cannot be opened here).
  function keeperResultNode(el, r, o) {
    const btn = (cls, text, title, run) => {
      const b = el("button", cls, text);
      b.type = "button";
      b.title = title;
      b.onclick = (ev) => {
        ev.stopPropagation();
        run();
      };
      return b;
    };
    const card = el("div", `keeper-result ${r.outcome}${o.compact ? " compact" : ""}`);
    const badge = el("span", `keeper-result-badge ${r.outcome}`, o.compact ? r.glyph : `${r.glyph} ${r.badge}`);
    badge.title = r.badge;
    card.appendChild(badge);
    const main = el("div", "keeper-result-main");
    const head = el("div", "keeper-result-head");
    if (r.did) head.appendChild(el("span", "keeper-result-did", r.did));
    if (r.ref)
      head.appendChild(r.url ? btn("keeper-ref", `${r.kindGlyph} ${r.ref}`, `Open ${r.url}`, () => o.openUrl(r.url)) : el("span", "keeper-ref", `${r.kindGlyph} ${r.ref}`));
    if (r.title) {
      const t = el("span", "keeper-result-title", r.title);
      t.title = r.title;
      head.appendChild(t);
    }
    main.appendChild(head);
    const line = (tag, cls, text) => {
      const x = el(tag, cls, text);
      x.title = text;
      return x;
    };
    if (o.compact) {
      const detail = r.sessionLine || r.summary;
      if (detail) main.appendChild(line("span", "keeper-result-line why", detail));
    } else {
      // `why` marks the line that explains the badge: the session's, else its own.
      if (r.summary) main.appendChild(el("div", "keeper-result-line" + (r.session ? "" : " why"), r.summary));
      if (r.session) {
        const row = el("div", "keeper-result-session");
        row.appendChild(el("span", `status-ring ${o.ring || "stashed"}`));
        const chip = btn("keeper-run-chip", r.session, o.sessionTitle || "", () => o.openSession && o.openSession());
        chip.disabled = !o.openSession;
        row.appendChild(chip);
        if (r.sessionLine) row.appendChild(line("span", "keeper-result-line why", r.sessionLine));
        main.appendChild(row);
      }
      if (r.links.length) {
        const links = el("div", "keeper-result-links");
        for (const l of r.links) links.appendChild(btn("keeper-ref", l.label || "link", `Open ${l.url}`, () => o.openUrl(l.url)));
        main.appendChild(links);
      }
    }
    card.appendChild(main);
    if (o.compact && o.openSession) card.appendChild(btn("", "Open", `Open the session ${r.session}`, o.openSession));
    return card;
  }

  const needsYou = (r) => r.outcome === "attention" || r.outcome === "failed";
  /// How long a result that needs you keeps saying so.
  const NEEDS_MS = 24 * 3600 * 1000;

  /// The results that need you now: per thing, only what its newest run
  /// says (a PR that failed at 9 and was reviewed at 10 needs nothing).
  function keeperNeeds(view, now) {
    const seen = new Set();
    const out = [];
    for (const o of (view && view.outcomes) || []) {
      for (const r of o.results || []) {
        const key = `${r.kind}:${r.ref || r.title}`;
        if (seen.has(key)) continue;
        seen.add(key);
        if (needsYou(r) && now - o.at < NEEDS_MS) out.push({ ...resultView(r), at: o.at, callId: o.callId });
      }
    }
    return out;
  }

  /// A run's line without its "· 2 need you" part, for a place that shows
  /// that count beside it.
  function withoutNeeds(line) {
    return String(line || "").replace(/ · \d+ needs? you/, "");
  }

  /// The calls feed's filter: every call, or only the runs with something
  /// that needs you (and, inside them, only those results).
  function keeperFeedView(view, row, now, filter) {
    const rows = [];
    for (const c of (view && view.calls) || []) {
      const run = (view.runs || []).find((r) => r.callId === c.id) || null;
      const outcome = run ? keeperOutcomeOf(view, run) : (view.outcomes || []).find((o) => o.callId === c.id && !o.startedAt) || null;
      const results = ((outcome && outcome.results) || []).map(resultView);
      const named = new Set(results.map((r) => r.sessionId).filter(Boolean));
      rows.push({
        id: c.id,
        ...callLine(c, now),
        run: run ? keeperRunView(run, row, view.calls, now, outcome) : null,
        line: outcome ? outcome.line : "",
        results,
        // Sessions this call started that no result names.
        started: (view.started || []).filter((st) => startedCallId(view, st) === c.id && !named.has(st.sid)),
        needs: results.filter(needsYou).length,
      });
    }
    const needing = rows.filter((r) => r.needs);
    return {
      filter: filter === "needs" && needing.length ? "needs" : "all",
      rows: filter === "needs" && needing.length ? needing.map((r) => ({ ...r, results: r.results.filter(needsYou) })) : rows,
      counts: { all: rows.length, needs: needing.reduce((n, r) => n + r.needs, 0) },
    };
  }

  /// The id of the call whose run started a session: recorded at the start,
  /// else the run that names the session. "" when nothing says.
  function startedCallId(view, st) {
    if (st.call) return st.call;
    const run = ((view && view.runs) || []).find((r) => r.callId && st.name && (r.started || []).includes(st.name));
    return run ? run.callId : "";
  }

  /// The call that started a session, as its row links to it: the call's
  /// id and its line. Null when the call is unknown or not loaded.
  function startedCall(view, st, now) {
    const id = startedCallId(view, st);
    const call = id ? ((view && view.calls) || []).find((c) => c.id === id) : null;
    return call ? { id, text: callLine(call, now).text, hasRun: ((view && view.runs) || []).some((r) => r.callId === id) } : null;
  }

  /// One page of a list `total` long of which `loaded` rows are here:
  /// which rows to show, and how many older ones to fetch first (`need`).
  function pageWindow(total, loaded, page, size) {
    const per = Math.max(1, size || 20);
    const pages = Math.max(1, Math.ceil(total / per));
    const at = Math.min(Math.max(0, page || 0), pages - 1);
    const from = at * per;
    const to = Math.min(from + per, total);
    return { page: at, pages, size: per, from, to, total, need: Math.max(0, to - loaded), label: total ? `${from + 1}–${to} of ${total}` : "" };
  }

  /// A keeper's view with the older calls paged in so far (`hist`: calls,
  /// runs, outcomes) behind its latest ones. A call that left the latest
  /// window stays, so the list never has a hole.
  function withHistory(view, hist) {
    if (!hist || !view) return view;
    const fresh = (list, key) => {
      const seen = new Set((list || []).map(key));
      return (old) => !seen.has(key(old));
    };
    const calls = (view.calls || []).concat((hist.calls || []).filter(fresh(view.calls, (c) => c.id)));
    // A paged run knows its call; the same run in the latest view may not.
    const paged = new Map((hist.runs || []).filter((r) => r.callId).map((r) => [r.startedAt, r]));
    const runs = (view.runs || []).map((r) => (!r.callId && paged.has(r.startedAt) ? paged.get(r.startedAt) : r));
    const runKey = (r) => r.startedAt;
    const outKey = (o) => `${o.callId || ""}|${o.startedAt || 0}`;
    return {
      ...view,
      calls,
      runs: runs.concat((hist.runs || []).filter(fresh(runs, runKey))),
      outcomes: (view.outcomes || []).concat((hist.outcomes || []).filter(fresh(view.outcomes, outKey))),
    };
  }

  /// `hist` after one more page (a `keeper_calls_page` answer) and the
  /// latest view: only what belongs to a call is kept.
  function addHistory(hist, view, page) {
    const merged = withHistory(view, hist);
    const calls = merged.calls.concat(((page && page.calls) || []).filter((c) => !merged.calls.some((x) => x.id === c.id)));
    const ids = new Set(calls.map((c) => c.id));
    const mine = (list) => (list || []).filter((x) => x.callId && ids.has(x.callId));
    const uniq = (list, key) => [...new Map(list.map((x) => [key(x), x])).values()];
    return {
      calls,
      runs: uniq(mine(hist && hist.runs).concat(mine(page && page.runs)), (r) => r.startedAt),
      outcomes: uniq(mine(hist && hist.outcomes).concat(mine(page && page.outcomes)), (o) => `${o.callId}|${o.startedAt || 0}`),
    };
  }

  /// What each session the keeper started was for: session id → the newest
  /// result naming it.
  function keeperStartedFor(view) {
    const out = {};
    for (const o of (view && view.outcomes) || [])
      for (const r of o.results || []) if (r.sessionId && !out[r.sessionId]) out[r.sessionId] = resultView(r);
    return out;
  }

  /// The inbox's keeper rows: one per keeper with results that need you.
  function keeperInboxRows(views, now) {
    const out = [];
    for (const v of views || []) {
      const needs = keeperNeeds(v, now);
      if (!needs.length) continue;
      const text = (r) => `${`${r.did} ${r.ref || r.title}`.trim()}${r.sessionLine || r.summary ? ` — ${r.sessionLine || r.summary}` : ""}`;
      out.push({
        id: v.keeper.id,
        name: v.keeper.name,
        // `sessionId`: a result whose session has an inbox row of its own
        // is told there (attention.js), with `about` as its context.
        items: needs.map((r) => ({ text: text(r), failed: r.outcome === "failed", sessionId: r.sessionId, about: r.ref || r.title, at: r.at })),
      });
    }
    return out;
  }

  /// The keeper's session row: the running one first, else any.
  function keeperRow(sessions, id) {
    const mine = (sessions || []).filter((s) => s.keeper === id);
    return mine.find((s) => s.is_running) || mine[0] || null;
  }

  const ago = (ms, now) => words().agoWords(ms, now);

  const CALL_STATES = {
    pending: { glyph: "⧖", label: "waiting to be delivered" },
    sent: { glyph: "✓", label: "delivered" },
    skipped: { glyph: "⊘", label: "skipped" },
    missed: { glyph: "◌", label: "missed" },
  };

  const SOURCES = {
    schedule: "scheduled",
    signal: "signal",
    you: "you",
    webhook: "webhook",
    github: "GitHub",
    linear: "Linear",
    jira: "Jira",
    slack: "Slack",
    session: "session",
    keeper: "keeper",
    hook: "hook",
  };

  /// A call's reply, in a few words: where it went, or why it did not.
  function replyLine(call) {
    if (!call.replyTo) return "";
    if (call.replied === "posted") return `↩ replied to ${call.replyTo}`;
    if (call.replied) return `↩ ${call.replied}`;
    return call.state === "sent" ? `↩ reply goes to ${call.replyTo}` : "";
  }

  /// One line of a keeper's call history.
  function callLine(call, now) {
    const st = CALL_STATES[call.state] || CALL_STATES.pending;
    const what = call.reason || (call.text || "").split("\n")[0] || "call";
    const from = call.from ? ` from ${call.from}` : "";
    return {
      glyph: st.glyph,
      state: call.state,
      text: `${SOURCES[call.source] || call.source || "call"}${from} · ${what}`,
      when: ago(call.sentAt || call.at, now),
      note: call.note || "",
      reply: replyLine(call),
      replyFailed: !!call.replied && call.replied !== "posted",
      title: [st.label, call.note, replyLine(call), call.text].filter(Boolean).join("\n\n"),
      cancellable: call.state === "pending",
    };
  }

  /// A keeper card: everything the view shows about one keeper.
  function keeperCard(view, sessions, settings, now) {
    const k = view.keeper;
    const row = keeperRow(sessions, k.id);
    const limit = k.dailyCalls || settings.dailyCalls || 0;
    return {
      id: k.id,
      name: k.name,
      // What it is for: its own line, else its charter's first (keeper_bus::about_line).
      about: view.about || "",
      agent: k.agent || "claude",
      cwd: k.cwd,
      home: view.home,
      paused: !!k.paused,
      state: keeperState(view, row, !!settings.enabled),
      rowId: row ? row.id : "",
      today: `${view.callsToday || 0}/${limit} calls today`,
      wakes: (k.wakes || []).map((w, i) => ({
        id: w.id,
        kind: (w.on && w.on.kind) || "",
        text: (view.wakes || [])[i] || "",
        next: (view.next || {})[w.id] || "",
        enabled: w.enabled !== false,
      })),
      hasWebhook: (k.wakes || []).some((w) => w.on && w.on.kind === "webhook" && w.enabled !== false),
      report: k.report || "",
      propose: !!k.propose,
      calls: (view.calls || []).map((c) => ({ id: c.id, ...callLine(c, now) })),
      pending: (view.calls || []).filter((c) => c.state === "pending").length,
      run: keeperLatestRun(view) ? keeperRunView(keeperLatestRun(view), row, view.calls, now, keeperOutcomeOf(view, keeperLatestRun(view))) : null,
      needs: keeperNeeds(view, now),
    };
  }

  const list = (xs) => (xs || []).join(", ");
  const split = (s) =>
    String(s || "")
      .split(/[\s,]+/)
      .map((x) => x.replace(/^[@#]/, "").trim())
      .filter(Boolean);

  /// A wake as the editor's form holds it.
  function wakeDraft(w) {
    const on = (w && w.on) || { kind: "daily", at: "09:00", days: WEEKDAYS };
    const kind = KEEPER_KINDS.some((x) => x.id === on.kind) ? on.kind : "daily";
    return {
      id: (w && w.id) || "",
      kind,
      minutes: on.kind === "every" ? on.minutes : 60,
      at: on.kind === "daily" ? on.at : "09:00",
      days: on.kind === "daily" ? (on.days && on.days.length ? [...on.days] : [...KEEPER_DAYS]) : [...WEEKDAYS],
      signal: on.kind === "signal" ? on.signal : "handback",
      project: on.kind === "signal" ? on.project || "" : "",
      item: on.kind === "signal" ? on.item || "" : "",
      repos: on.kind === "github" || on.kind === "github-notifications" ? list(on.repos) : "",
      reasons: on.kind === "github-notifications" ? [...(on.reasons || [])] : ["review_requested", "mention"],
      from: on.kind === "github" || on.kind === "slack" ? list(on.from) : "",
      channels: on.kind === "slack" ? list(on.channels) : "",
      apps: on.kind === "slack" ? [...(on.apps || [])] : [],
      every: on.kind === "slack" && on.every ? on.every : 30,
      poll: POLLED_KINDS.includes(on.kind) && on.every ? on.every : 5,
      tracker: on.kind === "tracker" ? on.tracker || "linear" : "linear",
      label: on.kind === "tracker" ? on.label || "" : "keeper",
      event: on.kind === "hook" ? on.event || "stop" : "stop",
      cwd: on.kind === "hook" ? on.cwd || "" : "",
      tool: on.kind === "hook" ? on.tool || "" : "",
      prompt: (w && w.prompt) || "",
      skill: (w && w.skill) || "",
      enabled: !w || w.enabled !== false,
    };
  }

  /// A skill field as stored: no leading `/`, `name` or `plugin:name`; "" is none.
  function cleanSkill(x) {
    const s = String(x || "").trim().replace(/^\/+/, "");
    return !s || /^[A-Za-z0-9._:-]{1,80}$/.test(s) ? { skill: s } : { error: `'${s}' is not a skill name` };
  }

  /// A wake draft in a few words, for the editor's summary.
  function draftWords(d) {
    const sig = KEEPER_SIGNALS.find((x) => x.id === d.signal);
    const ev = KEEPER_HOOK_EVENTS.find((x) => x.id === d.event);
    const preset = DAY_PRESETS.find((p) => p.id === dayPresetOf(d.days));
    switch (d.kind) {
      case "daily":
        return `${preset ? preset.label.toLowerCase() : (d.days || []).join(", ")} at ${d.at}`;
      case "every":
        return `every ${minutesLabel(Number(d.minutes))}`;
      case "signal":
        return sig ? `when ${sig.label}` : "on a signal";
      case "hook":
        return ev ? `when a session ${ev.label}` : "on a session event";
      case "github":
        return "when asked on GitHub";
      case "github-notifications": {
        const names = (d.reasons || []).map((id) => (KEEPER_NOTIFICATION_REASONS.find((r) => r.id === id) || { label: id }).label.toLowerCase());
        return names.length ? `on a GitHub notification (${names.join(", ")})` : "on any GitHub notification";
      }
      case "tracker":
        return `when a ticket is labelled ${d.label || "…"}`;
      case "slack": {
        const apps = KEEPER_SLACK_APPS.filter((a) => (d.apps || []).includes(a.id)).map((a) => a.label);
        const pings = apps.length ? `when ${apps.join(" or ")} pings you on Slack` : "";
        const asked = split(d.channels).length ? "when asked on Slack" : "";
        return [pings, asked].filter(Boolean).join(" or ") || "when asked on Slack";
      }
      default:
        return "on a webhook";
    }
  }

  /// The editor's one-sentence summary of what the keeper will do.
  function keeperSentence(form, drafts, agentLabel) {
    const on = (drafts || []).filter((d) => d.enabled !== false);
    const callers = (form.accepts || []).length ? "when you or a session call it" : "when you call it";
    const wakes = [...on.map((d) => draftWords(d) + (d.skill ? ` (runs ${d.skill})` : "")), callers + (form.skill ? ` (runs ${form.skill})` : "")];
    const when = wakes.length > 2 ? `${wakes.slice(0, -1).join(", ")} and ${wakes[wakes.length - 1]}` : wakes.join(" and ");
    const level = KEEPER_AUTONOMY.find((a) => a.id === form.autonomy);
    const r = form.report || "";
    const answers =
      r === "chat"
        ? "posts its answers to the chat webhook"
        : r === SLACK_ME
          ? "sends you its answers as a Slack DM"
          : r === SLACK_OWNER
            ? "DMs its answers on Slack to the person each call is about"
            : r.startsWith("slack:")
              ? `posts its answers in Slack${r === "slack:" || r === "slack:webhook" ? "" : ` ${r.slice(6)}`}`
              : "leaves its answers in its own session";
    const extras = [];
    if (form.propose) extras.push("may suggest draft workflow items");
    if (form.mayStart) extras.push("may start sessions");
    if (form.mayReview) extras.push("posts pull-request reviews itself");
    if (form.mayClean) extras.push("deletes what its steps name to free disk space");
    const name = String(form.name || "").trim() || "It";
    return `${name} wakes ${when}, runs on ${agentLabel || "its agent"}${level ? ` (${level.label})` : ""}, and ${answers}${extras.length ? `; it ${extras.join(" and ")}` : ""}.`;
  }

  /// A draft back into the wake the backend stores, or `{ error }`.
  function wakeFromDraft(d) {
    let on;
    const poll = Math.min(60, Math.max(1, Math.round(Number(d.poll)) || 5));
    if (d.kind === "every") {
      const minutes = Number(d.minutes);
      if (!Number.isInteger(minutes) || minutes < 5 || minutes > 1440) return { error: "Pick an interval" };
      on = { kind: "every", minutes };
    } else if (d.kind === "signal") {
      if (!KEEPER_SIGNALS.some((s) => s.id === d.signal)) return { error: "Pick a signal" };
      on = { kind: "signal", signal: d.signal, project: (d.project || "").trim() };
      const item = (d.item || "").trim();
      if (item) {
        if (!/^[^/\s]+\/[^/\s]+$/.test(item)) return { error: "A workflow item is <project>/<slug>" };
        if (d.signal === "session-errored") return { error: "A session signal is not about a workflow item" };
        on.item = item;
      }
    } else if (d.kind === "github") {
      const repos = split(d.repos);
      if (!repos.length) return { error: "Name at least one repository (owner/repo)" };
      const bad = repos.find((r) => !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(r));
      if (bad) return { error: `'${bad}' is not owner/repo` };
      on = { kind: "github", repos, from: split(d.from), every: poll };
    } else if (d.kind === "github-notifications") {
      const repos = split(d.repos);
      const bad = repos.find((r) => !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(r));
      if (bad) return { error: `'${bad}' is not owner/repo` };
      const reasons = KEEPER_NOTIFICATION_REASONS.map((r) => r.id).filter((id) => (d.reasons || []).includes(id));
      on = { kind: "github-notifications", reasons, repos, every: poll };
    } else if (d.kind === "tracker") {
      const label = (d.label || "").trim();
      if (!label || label.includes('"')) return { error: "A tracker wake needs a label (no quotes)" };
      on = { kind: "tracker", tracker: d.tracker === "jira" ? "jira" : "linear", label, every: poll };
    } else if (d.kind === "slack") {
      const channels = split(d.channels);
      const apps = KEEPER_SLACK_APPS.map((a) => a.id).filter((id) => (d.apps || []).includes(id));
      if (!channels.length && !apps.length) return { error: "Pick an app to read, or name a Slack channel to check" };
      const bad = [...channels, ...split(d.from)].find((x) => !/^[A-Za-z0-9._-]{1,80}$/.test(x));
      if (bad) return { error: `'${bad}' is not a channel or person name` };
      const every = Number(d.every);
      if (!Number.isInteger(every) || every < 5 || every > 1440) return { error: "Pick how often it checks Slack" };
      on = { kind: "slack", channels, from: split(d.from), every };
      if (apps.length) on.apps = apps;
    } else if (d.kind === "hook") {
      if (!KEEPER_HOOK_EVENTS.some((e) => e.id === d.event)) return { error: "Pick what the session does" };
      const cwd = String(d.cwd || "").trim().replace(/\/+$/, "");
      if (cwd && !cwd.startsWith("/")) return { error: "The folder is an absolute path" };
      const tool = d.event === "tool-failed" ? String(d.tool || "") : "";
      if (!HOOK_TOOLS.includes(tool)) return { error: "Pick a tool" };
      on = { kind: "hook", event: d.event, cwd, tool };
    } else if (d.kind === "webhook") {
      on = { kind: "webhook" };
    } else {
      if (!/^([01]?\d|2[0-3]):[0-5]\d$/.test((d.at || "").trim())) return { error: "A time is HH:MM" };
      const days = KEEPER_DAYS.filter((x) => (d.days || []).includes(x));
      if (!days.length) return { error: "Pick at least one day" };
      on = { kind: "daily", at: d.at.trim(), days: days.length === 7 ? [] : days };
    }
    const sk = cleanSkill(d.skill);
    if (sk.error) return sk;
    if ((on.kind === "daily" || on.kind === "every") && !(d.prompt || "").trim() && !sk.skill)
      return { error: "Say what the keeper does when this wakes it, or pick a skill for it" };
    return { wake: { id: d.id || "", on, prompt: (d.prompt || "").trim(), skill: sk.skill, enabled: d.enabled !== false } };
  }

  /// `report`s for a Slack DM (`SLACK_OWNER` / `SLACK_ME` in keeper.rs): to
  /// the person a call is about, and to you.
  const SLACK_OWNER = "slack:@owner";
  const SLACK_ME = "slack:@me";

  /// A report naming a Slack channel (not the webhook, not a DM).
  function isSlackChannelReport(r) {
    return String(r || "").startsWith("slack:") && r !== "slack:webhook" && r !== SLACK_OWNER && r !== SLACK_ME;
  }

  /// Where replies to calls nothing outside asked go: only destinations
  /// that would work, the others shown disabled with the fix. Slack follows
  /// `chat.slack.via` (`slackBy`): the keeper's own Slack tools,
  /// or clash's Slack webhook.
  function keeperReportChoices(settings, current) {
    const out = [{ id: "", label: "Nowhere — it answers in its session" }];
    out.push({
      id: "chat",
      label: "The chat webhook",
      disabled: !settings.chatWebhookSet,
      title: settings.chatWebhookSet ? "The Slack webhook, else Discord's (Settings › Connections)" : "Set a Slack or Discord webhook in Settings › Connections first",
    });
    if (settings.slackBy === "webhook") {
      out.push({
        id: "slack:webhook",
        label: "Slack, through clash's webhook",
        disabled: !settings.slackWebhookSet,
        title: settings.slackWebhookSet ? "chat.slack.webhook" : "Set the Slack webhook in Settings › Connections first",
      });
    } else {
      out.push({ id: "slack:", label: "A Slack channel", title: `It posts there with its own Slack tools${settings.slackSkill ? `, through the ${settings.slackSkill} skill` : " (a Slack MCP or the browser)"}` });
      out.push({ id: SLACK_ME, label: "You — a Slack direct message", title: "A DM to the account its Slack tools are signed in as" });
      out.push({
        id: SLACK_OWNER,
        label: "The person it's about — a Slack direct message",
        title: "The author of the PR the call is about, a ticket's assignee, whoever asked — found in Slack by their GitHub name or email. When it is about nobody in particular, the DM comes to you.",
      });
      if (isSlackChannelReport(current) && current !== "slack:")
        out.push({ id: current, label: `Slack ${current.slice(6)} (now)` });
    }
    return out;
  }

  /// A workflow item's keepers: who watches it and for what, for its view.
  function itemKeeperLines(rows) {
    const label = (id) => (KEEPER_SIGNALS.find((s) => s.id === id) || { label: id }).label;
    return (rows || []).map((r) => ({
      id: r.id,
      name: r.name,
      watching: (r.watching || []).length > 0,
      text: (r.watching || []).length ? `watches it: when ${r.watching.map(label).join(", when ")}` : "not watching it",
    }));
  }

  /// The signals an item watch offers (the session signal is not about items).
  const ITEM_SIGNALS = KEEPER_SIGNALS.filter((s) => s.id !== "session-errored");

  /// The state's orb: a colour class and whether it pulses.
  function keeperOrb(st) {
    const map = {
      working: "orb-working",
      due: "orb-due",
      waking: "orb-due",
      blocked: "orb-blocked",
      idle: "orb-idle",
      finished: "orb-idle",
      failed: "orb-failed",
      stopped: "orb-asleep",
      paused: "orb-paused",
      asleep: "orb-asleep",
      off: "orb-asleep",
    };
    return map[st.id] || "orb-asleep";
  }

  function clock(ms) {
    const d = new Date(ms);
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  }

  function inWords(ms, now) {
    const m = Math.round((ms - now) / 60000);
    if (m <= 0) return "now";
    if (m < 60) return `in ${m} min`;
    if (m < 24 * 60) return `in ${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
    return `${["sun", "mon", "tue", "wed", "thu", "fri", "sat"][new Date(ms).getDay()]} ${clock(ms)}`;
  }

  /// The wakes that fire on their own over the next `hours`: one mark per
  /// firing (an interval repeats from its next time), soonest first.
  function timelineMarks(view, now, hours = 24) {
    const end = now + hours * 3600000;
    const next = view.nextAt || {};
    const out = [];
    (view.keeper.wakes || []).forEach((w, i) => {
      if (w.enabled === false || view.keeper.paused) return;
      const at = next[w.id];
      if (!at) return;
      const on = w.on || {};
      const step = on.kind === "every" ? on.minutes : on.kind === "slack" ? on.every : 0;
      for (let t = Math.max(at, now), n = 0; t <= end && n < 48; n++) {
        out.push({ at: t, pos: (t - now) / (end - now), wake: w.id, kind: on.kind, text: (view.wakes || [])[i] || "", label: clock(t) });
        if (!step) break;
        t += step * 60000;
      }
    });
    return out.sort((a, b) => a.at - b.at);
  }

  /// The same marks, one lane per wake, in the keeper's wake order.
  function timelineLanes(view, now, hours = 24) {
    const marks = timelineMarks(view, now, hours);
    const lanes = [];
    for (const m of marks) {
      let lane = lanes.find((l) => l.wake === m.wake);
      if (!lane) lanes.push((lane = { wake: m.wake, kind: m.kind, text: m.text, marks: [] }));
      lane.marks.push(m);
    }
    const order = (view.keeper.wakes || []).map((w) => w.id);
    return lanes.sort((a, b) => order.indexOf(a.wake) - order.indexOf(b.wake));
  }

  /// The soonest wake that fires on its own, in words, or "".
  function nextWake(view, now) {
    const m = timelineMarks(view, now, 24 * 8)[0];
    return m ? inWords(m.at, now) : "";
  }

  const KIND_GLYPH = { daily: "⏰", every: "↻", signal: "◎", hook: "⚡", github: "⌥", "github-notifications": "✉", tracker: "▣", slack: "#", webhook: "⇲" };

  /// The keeper's wiring: what wakes it, and where its work goes.
  function keeperWiring(view, settings, proposals) {
    const k = view.keeper;
    const triggers = (k.wakes || []).map((w, i) => ({
      id: w.id,
      index: i,
      kind: (w.on && w.on.kind) || "",
      glyph: KIND_GLYPH[(w.on && w.on.kind) || ""] || "•",
      text: (view.wakes || [])[i] || "",
      skill: w.skill || "",
      on: w.enabled !== false,
      fired: (view.lastFired || {})[w.id] || 0,
    }));
    triggers.push({ id: "", kind: "you", glyph: "✎", text: "you, when you call it", skill: k.skill || "", on: true, fixed: true });
    const callers = (k.accepts || []).map((a) => (KEEPER_ACCEPTS.find((x) => x.id === a) || { label: a }).label.toLowerCase());
    if (callers.length) triggers.push({ id: "", kind: "callers", glyph: "⇄", text: `calls from ${callers.join(", ")}`, skill: k.skill || "", on: true, fixed: true, bus: true });
    const outputs = [];
    const report = k.report || "";
    outputs.push({
      id: "report",
      glyph: report ? "↩" : "▭",
      text:
        report === "chat"
          ? "replies to the chat webhook"
          : report === SLACK_OWNER
            ? "DMs the person it is about on Slack"
            : report === SLACK_ME
              ? "DMs you on Slack"
              : report.startsWith("slack:")
              ? `replies in Slack ${report.slice(6)}`
              : "answers in its own session",
      on: true,
    });
    outputs.push({
      id: "propose",
      glyph: "＋",
      text: k.propose ? `suggests work · ${proposals.length} draft${proposals.length === 1 ? "" : "s"}` : "suggests no work",
      on: !!k.propose,
    });
    const tells = view.tellsToday || 0;
    outputs.push({
      id: "tell",
      glyph: "⇢",
      text: k.tell === "any" ? `tells any session · ${tells} today` : k.tell === "callers" ? `tells its callers · ${tells} today` : "tells no session",
      on: !!k.tell,
    });
    const limit = k.startsPerDay || 3;
    outputs.push({
      id: "start",
      glyph: "▶",
      text: k.mayStart ? `starts sessions · ${view.startsToday || 0}/${limit} today` : "starts no session",
      on: !!k.mayStart,
    });
    outputs.push({
      id: "review",
      glyph: "✓",
      text: k.mayReview ? "posts PR reviews · approves or requests changes" : "posts no PR review",
      on: !!k.mayReview,
    });
    if (k.mayClean) outputs.push({ id: "clean", glyph: "⌫", text: "frees disk space · deletes what its steps name", on: true });
    outputs.push({ id: "notebook", glyph: "▤", text: "keeps notes in its notebook", on: true });
    return { triggers, outputs };
  }

  /// Workflow items this keeper filed, newest first.
  function keeperProposals(items, id) {
    return (items || [])
      .filter((it) => it.meta && it.meta.proposedBy === `keeper:${id}`)
      .sort((a, b) => (b.meta.createdAt || 0) - (a.meta.createdAt || 0));
  }

  /// Calls today against the limit, for the meter.
  function usage(view, settings) {
    const limit = view.keeper.dailyCalls || settings.dailyCalls || 0;
    const used = view.callsToday || 0;
    return { used, limit, frac: limit ? Math.min(1, used / limit) : 0, full: !!limit && used >= limit };
  }

  /// One row of the sidebar's KEEPERS section.
  /// A keeper's row: its state, then what it is doing right now, or how its
  /// last run went — what you would otherwise attach to its terminal to see.
  function keeperSidebarLine(view, sessions, settings, now) {
    const card = keeperCard(view, sessions, settings, now);
    const bits = [];
    const run = card.run;
    // What its last run achieved, when it has results to name; else how it ended.
    const did = run && run.status !== "working" && run.results.length ? run.line : "";
    const needs = card.needs.length;
    if (card.pending) bits.push(`${card.pending} waiting`);
    if (card.state.id === "blocked") bits.push("needs you");
    else if (card.state.id === "working" && run && run.status === "working") bits.push(run.line);
    else if (did) bits.push(`${did} · ${ago(run.endedAt, now)}`);
    else if (run && ["finished", "failed", "stopped"].includes(card.state.id))
      bits.push(run.status === "failed" ? `failed: ${run.error}` : `${run.label.toLowerCase()} ${ago(run.endedAt, now)}`);
    // Results of earlier runs still waiting for you.
    if (needs && !/needs? you|failed/.test(bits.join(" "))) bits.push(`${needs} need${needs === 1 ? "s" : ""} you`);
    const nw = nextWake(view, now);
    if (nw && !bits.length) bits.push(`next ${nw}`);
    if (!bits.length && run && card.state.id === "asleep") bits.push(`last run ${run.label.toLowerCase()} ${ago(run.endedAt, now)}`);
    return {
      id: card.id,
      name: card.name,
      about: card.about,
      state: card.state,
      orb: keeperOrb(card.state),
      sub: bits.join(" · ") || card.state.label,
      needs,
      agent: card.agent,
      rowId: card.rowId,
    };
  }

  /// Sessions keeper `id` started (`started_by: keeper:<id>`), running first.
  function keeperStartedRows(sessions, id) {
    const by = `keeper:${id}`;
    return (sessions || [])
      .filter((s) => s.started_by === by)
      .sort((a, b) => (b.is_running ? 1 : 0) - (a.is_running ? 1 : 0) || String(a.name || "").localeCompare(String(b.name || "")));
  }

  /// The keeper a session was started by, when that keeper still exists.
  function startedByKeeper(session, views) {
    const m = /^keeper:(.+)$/.exec((session && session.started_by) || "");
    return m && (views || []).some((v) => v.keeper.id === m[1]) ? m[1] : "";
  }

  /// How many keepers need you: blocked on a prompt.
  function keepersNeedingYouCount(views, sessions) {
    return (views || []).filter((v) => {
      const row = keeperRow(sessions, v.keeper.id);
      return row && row.is_running && row.status === "Prompting";
    }).length;
  }

  const SKILL_GROUPS = [
    ["clash", "clash's skills"],
    ["yours", "Your skills"],
    ["plugin", "From plugins"],
  ];

  /// The skill picker's groups for one wake (or a keeper's own calls): the
  /// catalog's skills matching `hints` (regex sources, a template's idea of
  /// what fits) first as "Suggested", then clash's, yours, the plugins'.
  /// A `current` skill the agent does not have stays, marked missing.
  function skillChoices(catalog, current, hints) {
    const list = catalog || [];
    const res = (hints || []).map((h) => new RegExp(h, "i"));
    const suggested = res.length ? list.filter((x) => res.some((r) => r.test(x.name))) : [];
    const groups = [];
    if (suggested.length) groups.push({ id: "suggested", label: "Suggested for this keeper", skills: suggested });
    for (const [src, label] of SKILL_GROUPS) {
      const skills = list.filter((x) => x.source === src && !suggested.includes(x));
      if (skills.length) groups.push({ id: src, label, skills });
    }
    const missing = !!current && !list.some((x) => x.name === current);
    if (missing) groups.push({ id: "missing", label: "Not installed for this agent", skills: [{ name: current, description: "this agent has no such skill — the call names it anyway", source: "missing" }] });
    return { groups, suggested: suggested.map((x) => x.name), missing };
  }

  /// Starting points for "New keeper…": the charter is written from these
  /// settings (`keeper::charter_template`), the wakes from here; everything
  /// stays editable.
  const KEEPER_TEMPLATES = [
    { id: "blank", name: "", label: "Blank", detail: "No wakes — call it yourself.", autonomy: null, wakes: [] },
    {
      id: "morning",
      group: "reports",
      skillHints: ["brief", "digest", "standup", "morning"],
      name: "Morning brief",
      label: "Morning brief",
      detail: "Weekdays at 09:00: what needs you today.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "daily", at: "09:00", days: WEEKDAYS },
          prompt:
            "Look at my open workflow items and their PRs and tell me, in a few lines, what needs me today and in which order. Change nothing.",
        },
      ],
    },
    {
      id: "ci",
      group: "prs",
      skillHints: ["\\bci\\b", "build", "pipeline", "flak"],
      name: "CI watcher",
      label: "CI watcher",
      detail: "A PR's checks fail (a workflow item's, or one of yours GitHub tells you about): flaky or real, the cause, the fix it would make. Pushes nothing.",
      autonomy: "look",
      job: "1. Find the failing run: `gh pr checks <url>`, then `gh run view <id> --log-failed`.\n2. Flaky or real? Compare with the same workflow's recent runs on the base branch (`gh run list --branch <base> --workflow <name>`). Flaky: the same test fails on and off there. Real: it fails only here, or where the diff changed.\n3. If it is real, find the cause in the change and say what fix you would make.\n4. Answer in a few lines: the PR, flaky or real, why, the fix. Push nothing.\n\nA notification that is not a failed run on one of my open pull requests: stop, and report nothing.",
      wakes: [
        { on: { kind: "signal", signal: "ci-failing", project: "" }, prompt: "A workflow item's pull request started failing its checks." },
        { on: { kind: "github-notifications", reasons: ["ci_activity"], repos: [] }, prompt: "GitHub says a CI run finished (the notification is below)." },
      ],
    },
    {
      id: "handback",
      group: "clash",
      name: "Hand-back reader",
      label: "Hand-back reader",
      detail: "When an agent hands an item back: what to check before deciding.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "signal", signal: "handback", project: "" },
          prompt:
            "An agent handed this workflow item back for a decision. Read its hand-off and latest review, and list what I should check before I decide.",
        },
      ],
    },
    {
      id: "pr-helper",
      group: "prs",
      name: "PR helper",
      label: "PR helper",
      detail: "Answers `/keeper pr-helper …` comments on your repositories.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "github", repos: [], from: [] },
          prompt: "Someone asked you on a pull request or issue. Read it and the code it is about, and answer in a few short paragraphs.",
        },
      ],
    },
    {
      id: "triage",
      group: "asks",
      skillHints: ["triage", "analy[sz]e-ticket", "investigat"],
      name: "Triage",
      label: "Ticket triage",
      detail: "A Linear issue labelled `keeper`, or a ticket the Linear or Jira app on Slack assigns you: where it lives in the code, what it found, a workflow item when it needs a change.",
      autonomy: "look",
      propose: true,
      job: "For each ticket:\n1. Skip it if your notebook lists it.\n2. Find where in the code it lives.\n3. Say what you found: on the ticket when the call says where to reply, otherwise to me.\n4. If it needs a change, propose a workflow item for it.\n5. Note the ticket in your notebook.",
      wakes: [
        { on: { kind: "tracker", tracker: "linear", label: "keeper" }, prompt: "A ticket was labelled for you." },
        { on: { kind: "slack", channels: [], from: [], apps: ["linear", "jira"], every: 30 }, prompt: "Keep only the tickets assigned to me, or that someone asks me to look at." },
      ],
    },
    {
      id: "reviewer",
      group: "prs",
      name: "Reviewer on call",
      label: "Reviewer on call",
      detail: "Any session asks it for a second look (`clash keeper call`): it runs clash-pr-review and answers the caller.",
      autonomy: "look",
      accepts: ["sessions", "workflow"],
      skill: "clash-pr-review",
      about: "Reviews a change on request with clash-pr-review (findings only, posts nothing) and answers the session that asked.",
      wakes: [],
    },
    {
      id: "unsticker",
      group: "clash",
      skillHints: ["debug"],
      name: "Unsticker",
      label: "Unsticker",
      detail: "When a tool fails in a session: find why and tell that session the fix.",
      autonomy: "look",
      tell: "any",
      wakes: [
        {
          on: { kind: "hook", event: "tool-failed", cwd: "", tool: "" },
          prompt:
            "A tool failed in another session. Find out why from its folder and what it was doing. If you know the fix, tell that session in a few lines; otherwise stay quiet.",
        },
      ],
    },
    {
      id: "review-requests",
      group: "prs",
      name: "Review requests",
      label: "Review requests",
      detail: "Someone asks for your review (GitHub's notifications, or the GitHub or Linear app on Slack) → a clash-pr-review session reviews the PR and posts its verdict itself; deep when the change is large or risky. Nothing to install.",
      autonomy: "auto",
      mayStart: true,
      startsPerDay: 5,
      mayReview: true,
      about: "Finds pull requests waiting on my review and starts one review session for each.",
      job: "For each pull request waiting on my review:\n1. Read its head commit (`gh pr view <url> --json isDraft,state,headRefOid`). Skip it if it is a draft or closed, or if your notebook already has it **at that commit**: nothing was pushed since your review, so there is nothing new to judge. A new commit on a PR you reviewed is a re-review, wanted only because my review is asked for again; say so in the session's prompt (step 3).\n2. Pick the depth. **Deep** when any of these holds, **standard** otherwise:\n   - 300 or more changed lines, or 10 or more files;\n   - a `!` in its title;\n   - a risky area: auth or permissions, migrations or schemas, payments, deleting or keeping data, concurrency, queues or events, a public or partner API, gateway or deploy config, secrets;\n   - you cannot tell.\n   Read `gh pr view <url> --json title,additions,deletions,changedFiles,files`, and `gh pr diff <url>` when the file names do not settle it.\n3. Start a session in that repository's checkout, named `Review <repo>#<number>`, running the `clash-pr-review` skill with the prompt `<url> Depth: <depth>. Interactive: no.` — for a re-review add `Re-review: you reviewed <old commit>; check what changed since and whether each earlier finding was fixed, and do not raise again what is fixed or settled.` It posts the review and its verdict itself.\n4. Note the PR and its head commit in your notebook (replacing an older line for that PR), so the same commit is never reviewed twice.\n5. Report one result per PR: *started a review of* with the session's name and the depth's reason, or `failed` with the reason (no checkout found).\n\nA notification or message that is not about a pull request waiting on my review: stop, and report nothing.",
      wakes: [
        { on: { kind: "github-notifications", reasons: ["review_requested"], repos: [] }, prompt: "GitHub asks for my review (the notification is below)." },
        { on: { kind: "slack", channels: [], from: [], apps: ["github", "linear"], every: 30 }, prompt: "Keep only the messages asking for my review of a pull request." },
        { on: { kind: "every", minutes: 120 }, prompt: "Sweep for what the other wakes missed: `gh search prs --review-requested=@me --state=open`." },
        { on: { kind: "webhook" }, enabled: false, prompt: "A GitHub webhook event is below." },
      ],
    },
    {
      id: "asked-of-me",
      group: "asks",
      name: "Asked of me",
      label: "Asked of me",
      detail: "Someone mentions or assigns you on GitHub, or the GitHub, Linear or Jira app pings you on Slack: who wants what, with a draft answer. Posts nothing.",
      autonomy: "look",
      about: "Tells me who asked what of me on GitHub, Linear or Jira, with a draft answer, and posts nothing.",
      job: "For each new mention, assignment or question for me:\n1. Skip it if your notebook lists it, or if it is a review request, a CI run or a bare status change.\n2. Open it (`gh issue view` or `gh pr view` with `--comments`, or the ticket with your tracker tools) and read what it is about.\n3. Tell me in two or three lines: who, where (a link), what they want, and a draft answer I could post.\n4. Note it in your notebook. Post nothing anywhere.\n5. Report one result per ask, `attention` when it waits on me.",
      wakes: [
        { on: { kind: "github-notifications", reasons: ["mention", "team_mention", "assign"], repos: [] }, prompt: "Someone mentioned or assigned me on GitHub (the notification is below)." },
        { on: { kind: "slack", channels: [], from: [], apps: ["github", "linear", "jira"], every: 30 }, prompt: "Keep only the messages that ask something of me." },
      ],
    },
    {
      id: "my-prs",
      group: "prs",
      skillHints: ["my-prs", "pr-status"],
      name: "My PRs",
      label: "My PRs",
      detail: "Weekdays at 09:30: your open PRs that need you — failing checks, review threads waiting on you, conflicts, ready to merge.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "daily", at: "09:30", days: WEEKDAYS },
          prompt:
            "List my open pull requests (`gh search prs --author=@me --state=open`). For each: its checks, the review threads waiting on me (flag those older than two days), conflicts and approvals. Tell me which need me today and why, one line each, failing first and ready to merge last. Change nothing.",
        },
      ],
    },
    {
      id: "weekly",
      group: "reports",
      skillHints: ["recap", "weekly", "standup"],
      name: "Weekly recap",
      label: "Weekly recap",
      detail: "Fridays at 16:00: what you merged, reviewed and left open this week, ready to paste.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "daily", at: "16:00", days: ["fri"] },
          prompt:
            "Write my weekly recap from GitHub: the pull requests I merged, the ones I reviewed and the ones still open, this week (`gh search prs` with `--author=@me` / `--reviewed-by=@me` and `--updated` since Monday). Short markdown, grouped by repository, ready to paste in a standup. Post it nowhere.",
        },
      ],
    },
    {
      id: "deps",
      group: "prs",
      skillHints: ["dependenc", "renovate", "dependabot", "upgrade", "bump"],
      name: "Dependency PRs",
      label: "Dependency PRs",
      detail: "Mondays at 10:00: open Dependabot / Renovate PRs, which are green and safe to merge, which need a look.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "daily", at: "10:00", days: ["mon"] },
          prompt:
            "List the open dependency pull requests on the repositories in your working folder (`gh search prs --state=open --author=app/dependabot` and `--author=app/renovate`). For each: checks, whether it is a patch, minor or major bump, and anything in its release notes that breaks. Group them: ready to merge, needs a look, failing. Merge nothing, comment nothing.",
        },
      ],
    },
    {
      id: "shipped",
      group: "reports",
      skillHints: ["release", "ship"],
      name: "Shipped?",
      label: "Merged → shipped",
      detail: "Weekdays at 17:00: your PRs merged this week, and whether each has reached a release yet.",
      autonomy: "look",
      wakes: [
        {
          on: { kind: "daily", at: "17:00", days: WEEKDAYS },
          prompt:
            "Find my pull requests merged in the last 7 days (`gh search prs --author=@me --merged --sort=updated`). For each, say whether it has shipped: its merge commit is in a published release (`gh pr view <url> --json mergeCommit` against `gh release list` / `gh release view <tag>`), or a release is still waiting. Skip the ones your notebook already marks shipped and mark the new ones. One line each, waiting first. Change nothing.",
        },
      ],
    },
    {
      id: "answer-threads",
      group: "prs",
      name: "Answer threads",
      label: "Answer review threads",
      detail: "Someone reviews or comments on a PR of yours (GitHub's notifications, or the GitHub app on Slack; a sweep on weekdays at 10:30) → a clash-pr-review session answers every thread in place, fixing what is right to fix.",
      autonomy: "auto",
      mayStart: true,
      startsPerDay: 5,
      mayReview: true,
      about: "Starts one clash-pr-review session per PR of mine with review threads waiting on me.",
      job: "For each of my open pull requests with review threads waiting on me — the last comment is not mine and the thread is not resolved (`gh pr view <url> --comments`):\n1. Skip it if your notebook lists the same threads.\n2. Start a session in that repository's checkout, named `Answer <repo>#<number>`, running the `clash-pr-review` skill with the prompt `<url> Publish: respond-pr-comments. Interactive: no.` It answers every thread in place: it fixes what is right to fix (commit and push, then reply with the commit) and answers the rest with its reasoning.\n3. Note the PR and its threads in your notebook.\n4. Report one result per PR: *started answering the threads of* with the session's name, or `failed` with the reason.\n\nA notification or message that is not a review or comment by someone else on one of my open pull requests: stop, and report nothing.",
      wakes: [
        { on: { kind: "github-notifications", reasons: ["author", "comment"], repos: [] }, prompt: "GitHub says someone reviewed or commented on a pull request (the notification is below)." },
        { on: { kind: "slack", channels: [], from: [], apps: ["github"], every: 30 }, prompt: "Keep only the messages saying someone reviewed or commented on one of my pull requests." },
        {
          on: { kind: "daily", at: "10:30", days: WEEKDAYS },
          prompt: "Sweep for what the other wakes missed: `gh search prs --author=@me --state=open`.",
        },
        { on: { kind: "webhook" }, enabled: false, prompt: "A GitHub webhook event is below." },
      ],
    },
    {
      id: "disk",
      group: "machine",
      skillHints: ["disk", "clean", "prune", "space"],
      name: "Release disk space",
      label: "Release disk space",
      detail: "Mondays at 09:30: removes worktrees nothing uses, build output of repositories you have not touched lately, and Docker leftovers — then says what it freed and what it kept.",
      autonomy: "auto",
      mayClean: true,
      about: "Frees disk space under my working folder: unused worktrees, stale build output, Docker leftovers.",
      job: "Measure first (`df -h .`), and again at the end.\n1. **Worktrees.** Run `\"$CLASH_BIN\" worktrees clean` to see what it would remove, then again with `--yes`. It removes only worktrees that are clean, pushed and owned by no open workflow item or running session. Then `git worktree prune` in each repository.\n2. **Build output.** In each repository not modified for 14 days (`git log -1 --format=%cr`, no uncommitted change): use the tool's own cleaner where there is one (`cargo clean`, `go clean -cache`); otherwise delete only these folders when git ignores them (`git check-ignore -q <dir>`): `target`, `node_modules`, `dist`, `build`, `.next`, `.turbo`, `coverage`. Skip a repository a session is running in.\n3. **Docker**, when it is running: `docker system df`, then `docker container prune -f`, `docker image prune -f`, `docker builder prune -f --filter until=168h`, `docker network prune -f`. Never a volume, never `--volumes`, never `-a` on images.\n4. **Package caches**, only below 10% free: `npm cache clean --force`, `pnpm store prune`, `brew cleanup`.\n5. Note in your notebook what you removed and the space before and after.\n6. Report one result per kind of thing removed with the space it freed, and as `attention` what is large but not yours to delete: Docker volumes, a worktree with uncommitted or unpushed work, anything over 5 GB you did not recognise (`du -sh`).\n\nNever delete source files, anything git tracks, anything outside my working folder, or anything with uncommitted or unpushed work.",
      wakes: [
        { on: { kind: "daily", at: "09:30", days: ["mon"] }, prompt: "Free disk space, as your charter says." },
      ],
    },
  ];

  /// The picker's sections, in order; a template names one as `group`.
  const TEMPLATE_GROUPS = [
    { id: "prs", label: "Pull requests and CI" },
    { id: "asks", label: "Tickets and requests" },
    { id: "clash", label: "Workflow items and sessions" },
    { id: "reports", label: "Reports" },
    { id: "machine", label: "This machine" },
  ];

  const PROVIDER_NAMES = { openrouter: "OpenRouter", anthropic: "Anthropic", openai: "OpenAI", "amazon-bedrock": "Amazon Bedrock", "bedrock-mantle": "Bedrock Mantle", google: "Google", nous: "Nous" };

  /// A provider id as a heading: `openrouter` → OpenRouter, `x-y` → X Y.
  function providerLabel(id) {
    if (!id) return "";
    if (PROVIDER_NAMES[id]) return PROVIDER_NAMES[id];
    return id.split(/[-_]/).filter(Boolean).map((w) => w[0].toUpperCase() + w.slice(1)).join(" ");
  }

  /// The model picker's groups: clash's presets first, then one per provider
  /// in the catalog's order. `query` keeps the models whose name, value or
  /// provider holds every word of it; the current model always stays, marked
  /// "(now)" when nothing offers it any more.
  function keeperModelGroups(models, current, query) {
    const list = (models || []).slice();
    if (current && !list.some((m) => m.value === current)) list.push({ value: current, label: `${current} (now)`, detail: "", group: "" });
    const words = String(query || "").toLowerCase().split(/\s+/).filter(Boolean);
    const groups = [];
    let shown = 0;
    for (const m of list) {
      const group = m.group || "";
      const hay = `${m.label} ${m.value} ${group} ${providerLabel(group)}`.toLowerCase();
      if (m.value !== current && !words.every((w) => hay.includes(w))) continue;
      let g = groups.find((x) => x.group === group);
      if (!g) groups.push((g = { group, label: providerLabel(group), models: [] }));
      g.models.push(m);
      shown++;
    }
    groups.sort((a, b) => (a.group ? 1 : 0) - (b.group ? 1 : 0));
    return { groups, shown, total: list.length, catalog: list.some((m) => m.group) };
  }

  /// The new-keeper picker's cards: one per template, its glyph from its first wake.
  /// A card per preset; Blank is the picker's "Manual", not a card.
  function keeperTemplateCards() {
    return KEEPER_TEMPLATES.filter((t) => t.id !== "blank").map((t) => {
      const kind = (t.wakes[0] && t.wakes[0].on && t.wakes[0].on.kind) || "";
      const level = KEEPER_AUTONOMY.find((a) => a.id === t.autonomy);
      return { id: t.id, group: t.group, label: t.label, detail: t.detail, glyph: KIND_GLYPH[kind] || ((t.accepts || []).length ? "⇄" : "○"), autonomy: level ? level.label : "" };
    });
  }

  /// The new-keeper picker: the presets holding every word of `query`, in
  /// their sections; an empty section is left out.
  function keeperTemplatePicker(query) {
    const words = String(query || "").toLowerCase().split(/\s+/).filter(Boolean);
    const cards = keeperTemplateCards().filter((c) => {
      const hay = `${c.label} ${c.detail}`.toLowerCase();
      return words.every((w) => hay.includes(w));
    });
    return TEMPLATE_GROUPS.map((g) => ({ ...g, cards: cards.filter((c) => c.group === g.id) })).filter((g) => g.cards.length);
  }

  /// What an assisted keeper's session is first told: the clash-automate
  /// skill designs it with the human and proposes it.
  function assistedKeeperPrompt(want) {
    const what = String(want || "").trim();
    return `Use the clash-automate skill to design a keeper with me and propose it with \`clash keeper propose\`.${what ? ` What I want it to do: ${what}` : " Start by asking me what it should do."}`;
  }

  const api = {
    keeperTemplateCards,
    keeperTemplatePicker,
    assistedKeeperPrompt,
    TEMPLATE_GROUPS,
    KEEP_PRESETS,
    keeperModelGroups,
    DAY_PRESETS,
    dayPresetOf,
    timeGrid,
    withTime,
    providerLabel,
    KEEPER_HOOK_EVENTS,
    HOOK_TOOLS,
    KEEPER_ACCEPTS,
    KEEPER_TELL,
    STARTS_PRESETS,
    KEEPER_TEMPLATES,
    KEEPER_SLACK_APPS,
    KEEPER_SIGNALS,
    KEEPER_AUTONOMY,
    EVERY_PRESETS,
    SLACK_PRESETS,
    DAILY_LIMITS,
    SLEEP_PRESETS,
    POLL_PRESETS,
    PAGE_PRESETS,
    keeperSleepWords,
    pageWindow,
    withHistory,
    addHistory,
    startedCall,
    minutesLabel,
    autonomyOf,
    keeperOrb,
    timelineMarks,
    timelineLanes,
    nextWake,
    keeperWiring,
    keeperProposals,
    usage,
    keeperSidebarLine,
    keepersNeedingYouCount,
    keeperStartedRows,
    startedByKeeper,
    KEEPER_DAYS,
    KEEPER_KINDS,
    KEEPER_NOTIFICATION_REASONS,
    keeperResultNode,
    notificationReasonChoices,
    ITEM_SIGNALS,
    keeperReportChoices,
    skillChoices,
    cleanSkill,
    draftWords,
    keeperSentence,
    SLACK_ME,
    SLACK_OWNER,
    isSlackChannelReport,
    itemKeeperLines,
    replyLine,
    keeperState,
    keeperLatestRun,
    keeperRunStatus,
    keeperOutcomeOf,
    resultView,
    keeperNeeds,
    keeperFeedView,
    keeperStartedFor,
    keeperInboxRows,
    withoutNeeds,
    keeperRunView,
    runDuration,
    keeperRow,
    keeperCard,
    callLine,
    wakeDraft,
    wakeFromDraft,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
