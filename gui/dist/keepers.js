// Pure model of the ◉ Keepers view: a keeper's state from its session row,
// its wakes and calls as lines, and the editor's wake drafts. No DOM here:
// app.js renders it, gui/tests/keepers.test.js exercises it. The rules are
// the backend's (`application::keeper`); the contract is docs/keepers.md.
(function () {
  "use strict";
  const words = () => (typeof module !== "undefined" && module.exports ? require("./status-info.js") : window);
  const reg = () => (typeof module !== "undefined" && module.exports ? require("./agents.js") : window);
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
  /// A keeper's `dailyCalls` for no limit (domain::keeper::NO_CALL_LIMIT).
  const NO_CALL_LIMIT = 4294967295;
  /// A keeper's own limit: 0 is the shared one.
  const DAILY_LIMITS = [0, 5, 10, 24, 50, 100, 200, 500, NO_CALL_LIMIT];
  /// The shared `keepers.daily_calls`: 0 is no limit.
  const SHARED_DAILY_LIMITS = [5, 10, 24, 50, 100, 200, 500, 0];

  /// How many calls a keeper's wakes get a day; 0 is no limit
  /// (application::keeper::daily_limit).
  function dailyLimit(k, settings) {
    const n = (k && k.dailyCalls) || (settings && settings.dailyCalls) || 0;
    return n === NO_CALL_LIMIT ? 0 : n;
  }

  /// A daily limit in words, for its pickers and the overview.
  function dailyLimitWords(n, settings) {
    if (n === NO_CALL_LIMIT) return "no limit";
    if (n) return `${n} a day`;
    const shared = (settings && settings.dailyCalls) || 0;
    return `the shared limit (${shared ? `${shared} a day` : "none"})`;
  }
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
  /// A keeper's `parallelStarts` for no limit (domain::keeper::NO_START_LIMIT).
  const NO_START_LIMIT = 4294967295;
  /// How many of its started sessions may work at once.
  const STARTS_PRESETS = [1, 2, 3, 5, 10, NO_START_LIMIT];

  /// A start limit in words, for its picker (keeper_bus::starts_words).
  function startsLimitWords(n) {
    if (n === NO_START_LIMIT) return "any number at once";
    return (n || 3) === 1 ? "one at a time" : `at most ${n || 3} at once`;
  }

  /// Its started sessions at work now, and requests waiting for a slot.
  function startsNow(view) {
    const waiting = view.startsWaiting || 0;
    return `${view.startsRunning || 0} working${waiting ? `, ${waiting} waiting` : ""}`;
  }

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
    { id: "author", label: "Your threads", common: true, title: "Pull requests and issues you opened, whatever reason GitHub gives" },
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

  /// A keeper's `startTeam` that lets it choose per job — mirrors `AUTO_TEAM`
  /// in src/application/teams.rs (a test reads it).
  const AUTO_TEAM = "auto";

  /// How a keeper's started sessions run, after "starts sessions" / "may start
  /// sessions": empty for one session per job.
  function startTeamWords(team) {
    if (!team) return "";
    return team === AUTO_TEAM ? ", alone or as a team it picks per job" : ` as the ${team} team`;
  }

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
    if (view.keeper.holding) {
      if (row && row.is_running && row.status === "Prompting") return { id: "blocked", label: "waiting for you", cls: "wf-changes" };
      if (row && row.is_running && (rs === "working" || row.status !== "Waiting")) return { id: "working", label: "working", cls: "wf-review" };
      return { id: "holding", label: "holding calls", cls: "wf-changes" };
    }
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

  /// How a keeper is paused: `off`, `hold` (its wakes listen, their calls
  /// wait) or `full` (nothing wakes it) — `Pause` in application/keeper.rs.
  function keeperPause(k) {
    return k && k.paused ? "full" : k && k.holding ? "hold" : "off";
  }

  /// The pause buttons a keeper offers from where it stands: `mode` is what
  /// `set_keeper_pause` sets, `done` the line said once it did.
  function keeperPauseActions(k) {
    const resume = (title) => ({ mode: "off", label: "Resume", title, done: "Resumed" });
    const full = (label) => ({
      mode: "full",
      label,
      title: "Nothing wakes it: no schedule, poll, signal or webhook; your own calls still go through",
      done: "Paused — nothing wakes it; your own calls still go through",
    });
    switch (keeperPause(k)) {
      case "full":
        return [resume("Let its wakes call it again; what came while it was paused does not fire")];
      case "hold":
        return [resume("Deliver the calls it held, oldest first, and let its wakes call it again"), full("Pause fully")];
      default:
        return [
          {
            mode: "hold",
            label: "Hold calls",
            title: "It keeps listening; what its wakes raise waits until you resume it, or clear it. Your own calls still go through",
            done: "Holding its calls — they wait until you resume it",
          },
          full("Pause"),
        ];
    }
  }

  /// Every call still waiting for delivery: the view's count of all of them,
  /// else (an older peer) those among the calls it carries.
  function keeperWaitingCalls(view) {
    return typeof view.callsWaiting === "number" ? view.callsWaiting : (view.calls || []).filter((c) => c.state === "pending").length;
  }

  /// What a clear drops, in words — `waiting_words` in application/keeper.rs.
  function keeperWaitingWords(calls, starts, results = 0, skipped = 0) {
    const n = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
    const parts = [];
    if (calls || (!starts && !results && !skipped)) parts.push(n(calls, "waiting call"));
    if (starts) parts.push(n(starts, calls ? "start request" : "waiting start request"));
    if (results) parts.push(results === 1 ? "1 result that needs you" : `${results} results that need you`);
    if (skipped) parts.push(n(skipped, "skipped call"));
    return parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}` : parts[0];
  }

  /// The results that need you, over every run the view holds: what a clear
  /// marks done — `results_waiting` in application/keeper.rs.
  function keeperResultsWaiting(view) {
    return ((view && view.outcomes) || []).reduce((n, o) => n + (o.attention || 0) + (o.failed || 0), 0);
  }

  /// What *Clear…* offers for a keeper: clear everything still waiting —
  /// its calls (held or not), the start requests waiting for a free slot,
  /// the results that need you (marked done) and the skipped calls in its
  /// feed — and, while a run is in
  /// progress, stop it too. A run is in progress while its session lives and
  /// is not at its idle prompt, or its latest run is still working —
  /// `run_in_progress` in application/keeper.rs.
  function keeperClearPlan(view, row) {
    const name = (view.keeper && view.keeper.name) || "it";
    const starts = view.startsWaiting || 0;
    const calls = keeperWaitingCalls(view);
    const results = keeperResultsWaiting(view);
    const skipped = view.callsSkipped || 0;
    const waiting = calls + starts + results + skipped;
    const running = !!(row && row.is_running && (row.status !== "Waiting" || keeperRunStatus(keeperLatestRun(view), row) === "working"));
    const words = keeperWaitingWords(calls, starts, results, skipped);
    const choices = [];
    if (waiting) choices.push({ value: "waiting", label: `Clear ${words}`, primary: true });
    if (running) choices.push({ value: "stop", label: waiting ? "Clear them and stop its run" : "Stop its run", danger: true });
    const message = waiting && running
      ? `${name} has ${words} and a run in progress.`
      : waiting
        ? `Clear ${name}'s ${words}?`
        : running
          ? `Stop ${name}'s run in progress?`
          : "Nothing is waiting and no run is in progress.";
    const detail = [
      calls || skipped ? "Cleared and skipped calls leave its feed; none of them is delivered." : "",
      starts ? "A cleared start request starts no session." : "",
      results ? "Results are marked done: they stay in the feed and stop asking for you." : "",
      running ? "Stopping presses its agent's stop key, as ■ in its conversation does: the turn ends where it is." : "",
    ].filter(Boolean).join(" ");
    return { waiting, calls, starts, results, skipped, running, choices, message, detail };
  }

  /// The toast after *Clear…*: `r` is `clear_keeper_calls`'s answer.
  function keeperClearedLine(r) {
    const n = (r && r.cleared) || 0;
    const starts = (r && r.starts) || 0;
    const results = (r && r.results) || 0;
    const skipped = (r && r.skipped) || 0;
    const calls = n + starts + results + skipped ? `Cleared ${keeperWaitingWords(n, starts, results, skipped)}` : "";
    if (r && r.stopped) return calls ? `${calls} and stopped its run` : "Stopped its run";
    return calls || "Nothing was waiting";
  }

  const RUN_LOOK = {
    working: { glyph: "◐", label: "Working" },
    finished: { glyph: "✓", label: "Finished" },
    failed: { glyph: "✗", label: "Failed" },
    stopped: { glyph: "■", label: "Stopped" },
  };

  const runDuration = (ms) => words().runDuration(ms);

  const firstLine = (t) => String(t || "").trim().split("\n")[0].trim();
  /// An answer's first line as plain words: no emphasis, heading or list
  /// marks; a line ending in ":" carries the first three lines it
  /// introduces — `plain_line` in application/activity.rs.
  const plainWords = (l) =>
    l
      .trim()
      .replace(/^(#+|[-*+]|\d+\.)\s+/, "")
      .replace(/\*\*|__/g, "")
      .trim();
  const plainLine = (t) => {
    const lines = String(t || "").trim().split("\n").map(plainWords).filter(Boolean);
    const head = lines[0] || "";
    return head.endsWith(":") && lines.length > 1 ? `${head} ${lines.slice(1, 4).join("; ")}` : head;
  };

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
        ? words().stepLine(current, true)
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
        text: words().stepLine(st, working && i === steps.length - 1),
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
      results: ((outcome && outcome.results) || []).map((r) => resultView(r, outcome.callId)),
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
  /// `callId` names the call whose run it is (with `thing`, what marking
  /// it handled records).
  function resultView(r, callId) {
    const look = r.settled ? { glyph: "✓", label: "handled" } : RESULT_LOOK[r.outcome] || RESULT_LOOK.ok;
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
      settled: !!r.settled,
      callId: callId || "",
      thing: r.ref || r.title || "",
    };
  }

  /// One result (`resultView`) as its card, for the desktop and the phone
  /// alike. `el(tag, cls, text)` is the page's element factory; every field
  /// is set as text. `o`: `compact` (the calls feed's one-line form),
  /// `ring` (the session's status-ring class), `openUrl(url)`,
  /// `openSession` / `sessionTitle` (no `openSession`: it cannot be opened
  /// here), and `answer` / `settle`: what a result that needs you offers
  /// (tell the keeper what to do about it; mark it handled).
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
    // What it asks of you sits on a line of its own, under the result.
    const acts = needsYou(r) && r.callId && (o.answer || o.settle) ? el("div", "keeper-result-acts") : null;
    if (o.compact && o.openSession) (acts || card).appendChild(btn("", "Open", `Open the session ${r.session}`, o.openSession));
    if (acts) {
      if (o.answer) acts.appendChild(btn("primary", "Answer…", "Tell the keeper what to do about this", o.answer));
      if (o.settle) acts.appendChild(btn("", "Done", "Mark it handled: it stops asking for you", o.settle));
      (o.compact ? card : main).appendChild(acts);
      if (o.compact) card.className += " asks";
    }
    return card;
  }

  const needsYou = (r) => r.outcome === "attention" || r.outcome === "failed";

  /// The call that answers a result: what it was about, then your words.
  function keeperAnswerText(r, text) {
    const about = `${r.did} ${r.thing}`.trim();
    return `About what you reported (${about}${r.summary ? `: ${r.summary}` : ""}), my answer: ${String(text).trim()}`;
  }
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
        if (needsYou(r) && now - o.at < NEEDS_MS) out.push({ ...resultView(r, o.callId), at: o.at });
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
      const results = ((outcome && outcome.results) || []).map((r) => resultView(r, c.id));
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
      for (const r of o.results || []) if (r.sessionId && !out[r.sessionId]) out[r.sessionId] = resultView(r, o.callId);
    return out;
  }

  /// The inbox's keeper rows: one per keeper with results that need you or
  /// a standing rule it proposed.
  function keeperInboxRows(views, now) {
    const out = [];
    for (const v of views || []) {
      const needs = keeperNeeds(v, now);
      const rules = ruleProposals(v, now);
      if (!needs.length && !rules.length) continue;
      const text = (r) => `${`${r.did} ${r.ref || r.title}`.trim()}${r.sessionLine || r.summary ? ` — ${r.sessionLine || r.summary}` : ""}`;
      out.push({
        id: v.keeper.id,
        name: v.keeper.name,
        // `sessionId`: a result whose session has an inbox row of its own
        // is told there (attention.js), with `about` as its context.
        items: needs
          .map((r) => ({ text: text(r), failed: r.outcome === "failed", sessionId: r.sessionId, about: r.ref || r.title, at: r.at }))
          .concat(rules.map((p) => ({ text: `proposes a rule: ${p.text}`, failed: false, rule: true, about: "a standing rule", at: p.at }))),
      });
    }
    return out;
  }

  /// The editor's Standing rules field as the rules it saves: one a line,
  /// list markers dropped, none twice (normalize in keeper.rs).
  function rulesFromText(text) {
    const out = [];
    for (const line of String(text || "").split("\n")) {
      const rule = line.replace(/\s+/g, " ").replace(/^[-* ]+/, "").trim();
      if (rule && !out.includes(rule)) out.push(rule);
    }
    return out;
  }

  /// The standing rules a keeper proposed and you have not answered.
  function ruleProposals(view, now) {
    const list = (view && view.ruleProposals) || [];
    return list
      .filter((p) => p && typeof p.id === "string" && typeof p.text === "string" && p.text.trim())
      .map((p) => ({ id: p.id, text: p.text, why: typeof p.why === "string" ? p.why : "", at: Number(p.at) || 0, when: ago(Number(p.at) || 0, now) }));
  }

  /// NOTEBOOK_BUDGET in keeper.rs.
  const NOTEBOOK_BUDGET = 16 * 1024;

  /// The notebook's size against its budget, and the marks kept beside it.
  function notebookFacts(view) {
    const bytes = Math.max(0, Number(view && view.notebookBytes) || 0);
    const marks = Math.max(0, Math.floor(Number(view && view.marks) || 0));
    const over = bytes > NOTEBOOK_BUDGET;
    const kb = bytes < 1024 ? (bytes ? "under 1 KB" : "empty") : `${Math.round(bytes / 1024)} KB`;
    return {
      over,
      size: bytes ? `${kb} of ${NOTEBOOK_BUDGET / 1024}` : kb,
      sizeTitle: over
        ? "Over its budget: its next call tells it to cut the notebook down before anything else"
        : `A call past ${NOTEBOOK_BUDGET / 1024} KB tells the keeper to cut it down first`,
      marks: `${marks} mark${marks === 1 ? "" : "s"}`,
      marksTitle: "What it already handled (a PR at a commit, a ticket, a run): kept by clash for 90 days, outside the notebook",
    };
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
    const limit = dailyLimit(k, settings);
    return {
      id: k.id,
      name: k.name,
      // What it is for: its own line, else its charter's first (keeper_bus::about_line).
      about: view.about || "",
      agent: k.agent || reg().baseAgent(),
      cwd: k.cwd,
      home: view.home,
      paused: !!k.paused,
      pause: keeperPause(k),
      state: keeperState(view, row, !!settings.enabled),
      rowId: row ? row.id : "",
      today: limit ? `${view.callsToday || 0}/${limit} calls today` : `${view.callsToday || 0} calls today · no limit`,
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
      pending: keeperWaitingCalls(view),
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
    if (form.mayStart) extras.push(`may start sessions${startTeamWords(form.startTeam)}`);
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
      holding: "orb-paused",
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

  /// The All keepers page: the tiles, the ones that need you first, and the
  /// figures over them.
  const OVERVIEW_RANK = { blocked: 0, failed: 1, working: 2, waking: 2, due: 2, finished: 3, idle: 3, stopped: 4, asleep: 4, paused: 5, holding: 5, off: 5 };
  function keepersOverview(views, sessions, settings, now) {
    const tiles = (views || []).map((v) => ({ v, card: keeperCard(v, sessions, settings, now) }));
    const asks = (c) => keeperMoveOf(c) === "you";
    const rank = (c) => (asks(c) ? Math.min(1, OVERVIEW_RANK[c.state.id] ?? 1) : (OVERVIEW_RANK[c.state.id] ?? 3));
    tiles.sort((a, b) => rank(a.card) - rank(b.card) || a.card.name.localeCompare(b.card.name));
    const cards = tiles.map((t) => t.card);
    const working = cards.filter((c) => c.state.id === "working" || c.state.id === "waking").length;
    const needing = cards.filter(asks).length;
    const paused = cards.filter((c) => c.pause !== "off").length;
    let soonest = null;
    for (const { v } of tiles) {
      const m = timelineMarks(v, now, 24 * 8)[0];
      if (m && (!soonest || m.at < soonest.at)) soonest = { at: m.at, name: v.keeper.name };
    }
    const calls = (views || []).reduce((n, v) => n + (v.callsToday || 0), 0);
    const n = cards.length;
    const stats = [
      { id: "keepers", value: String(n), label: `keeper${n === 1 ? "" : "s"}${paused ? ` · ${paused} paused` : ""}` },
      { id: "working", value: String(working), label: "working now", cls: working ? "working" : "" },
      { id: "needs", value: String(needing), label: needing === 1 ? "needs you" : "need you", cls: needing ? "warn" : "" },
      soonest
        ? { id: "next", value: inWords(soonest.at, now), label: `next wake · ${soonest.name}` }
        : { id: "next", value: "—", label: "no wake scheduled" },
      { id: "calls", value: String(calls), label: `call${calls === 1 ? "" : "s"} today` },
    ];
    const balance = { you: 0, them: 0, oldest: 0 };
    for (const t of tiles) {
      t.move = keeperMoveOf(t.card);
      if (t.move === "you") {
        balance.you++;
        const at = keeperWaitSince(t.card, sessions);
        if (at && (!balance.oldest || at < balance.oldest)) balance.oldest = at;
      } else if (t.move === "them") balance.them++;
    }
    const sections = words()
      .MOVE_SECTIONS.map(([move, label]) => ({ move, label, tiles: tiles.filter((t) => t.move === move) }))
      .filter((s) => s.tiles.length);
    return { tiles, stats, sections, balance };
  }

  /// Whose move a keeper is on: `you` while it waits for you (at a prompt,
  /// a failed run, results that need you), `them` while it works or wakes,
  /// `rest` otherwise — the sessions' moves (status-info.js `moveOf`).
  function keeperMoveOf(card) {
    const id = card.state.id;
    if (id === "blocked" || id === "failed" || card.needs.length) return "you";
    if (id === "working" || id === "waking" || id === "due") return "them";
    return "rest";
  }

  /// The keeper page's eyebrow: whose move it is (`move`, `label`) and, in
  /// words, since when it waits, how long it has worked or when it wakes next.
  function keeperMoveLine(view, card, sessions, now) {
    const move = keeperMoveOf(card);
    if (move === "you") {
      const at = keeperWaitSince(card, sessions);
      const waited = at ? words().shortAgo(at, now) : "";
      return { move, label: "Your move", detail: waited ? `waits ${waited === "now" ? "since just now" : waited}` : "" };
    }
    if (move === "them") return { move, label: "Its move", detail: card.run && card.run.status === "working" ? `working ${card.run.when}` : card.state.label };
    const nw = nextWake(view, now);
    return { move, label: "At rest", detail: nw ? `next ${nw}` : card.wakes.some((w) => w.enabled) ? "waits for a signal" : "only when called" };
  }

  /// Since when a keeper on your move waits (epoch millis, 0 when unknown):
  /// its session's last activity at a prompt, else when its last run ended.
  function keeperWaitSince(card, sessions) {
    if (card.state.id === "blocked") {
      const row = (sessions || []).find((s) => s.id === card.rowId);
      const at = row ? words().stampOf(row.last_modified) : 0;
      if (at) return at;
    }
    return (card.run && card.run.endedAt) || 0;
  }

  /// The latest calls across every keeper, newest first, each with how its
  /// run went (or the call's own state, before a run).
  function keepersRecent(views, sessions, now, max = 8) {
    const out = [];
    for (const v of views || []) {
      const row = keeperRow(sessions, v.keeper.id);
      for (const c of v.calls || []) {
        const o = (v.outcomes || []).find((x) => x.callId === c.id) || null;
        const run = (v.runs || []).find((r) => r.callId === c.id);
        const rv = run ? keeperRunView(run, row, v.calls, now, o) : null;
        const call = callLine(c, now);
        out.push({
          keeper: v.keeper.id,
          name: v.keeper.name,
          at: c.sentAt || c.at || 0,
          ...call,
          state: rv ? rv.status : call.state,
          glyph: rv ? rv.glyph : call.glyph,
          line: withoutNeeds(rv ? rv.line : o ? o.line : ""),
        });
      }
    }
    return out.sort((a, b) => b.at - a.at).slice(0, max);
  }

  /// A tile's wakes, as chips: the enabled ones, at most `max`, and how
  /// many more there are.
  function keeperTileWakes(card, max = 3) {
    const on = card.wakes.filter((w) => w.enabled && w.text);
    return { chips: on.slice(0, max).map((w) => ({ glyph: KIND_GLYPH[w.kind] || "◎", text: w.text })), more: Math.max(0, on.length - max) };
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
    outputs.push({
      id: "start",
      glyph: "▶",
      text: k.mayStart ? `starts sessions${startTeamWords(k.startTeam)} · ${startsNow(view)} · ${startsLimitWords(k.parallelStarts)}` : "starts no session",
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
    const limit = dailyLimit(view.keeper, settings);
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
    const move = keeperMoveOf(card);
    return {
      id: card.id,
      name: card.name,
      about: card.about,
      state: card.state,
      orb: keeperOrb(card.state),
      move,
      since: move === "you" ? keeperWaitSince(card, sessions) : 0,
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
  /// Every preset runs at Auto: its wakes fire with nobody watching, and a
  /// lower level stops at the first command. What it may do is its charter's.
  const KEEPER_TEMPLATES = [
    { id: "blank", name: "", label: "Blank", detail: "No wakes — call it yourself.", autonomy: null, wakes: [] },
    {
      id: "morning",
      group: "reports",
      skillHints: ["brief", "digest", "standup", "morning"],
      name: "Morning brief",
      label: "Morning brief",
      detail: "Weekdays at 09:00: what needs you today across your workflow items, your PRs and the reviews asked of you, most urgent first.",
      autonomy: "auto",
      about: "Tells me each weekday morning what needs me today, most urgent first, and changes nothing.",
      job: "### When\nEach morning: gather what needs me today, changing nothing.\n\n### Steps\n1. **Workflow items** waiting on me: each `meta.json` under clash's workflows folder (`~/.clash/workflows/<project>/<item>/` unless I moved it) whose `status` is `plan-review`, `diff-review`, `pr-draft` or `pr-ready`, and any with open decisions in `decisions.json`.\n2. **My pull requests** (`gh search prs --author=@me --state=open`): failing checks, conflicts, review threads waiting on me, approved and ready to merge.\n3. **Reviews asked of me** (`gh search prs --review-requested=@me --state=open`), oldest first.\n4. Order by who is blocked: reviews others wait on, then failing checks, then decisions on items, then what is ready to merge.\n5. For each thing, read its mark (its link, or `<project>/<item>` for an item): marked, it has waited since then, so say for how many days; not marked, mark it.\n6. Answer in at most eight lines, one per thing: what it is (a link), why it needs me, the one action to take, the days it has waited. Then one line counting what you left out. Nothing needs me: say so in one line.\n\n### Report\nOne result per line of the brief, `attention`; an empty list on a quiet day.",
      wakes: [
        { on: { kind: "daily", at: "09:00", days: WEEKDAYS }, prompt: "It is morning: write today's brief." },
      ],
    },
    {
      id: "ci",
      group: "prs",
      skillHints: ["\\bci\\b", "build", "pipeline", "flak"],
      name: "CI watcher",
      label: "CI watcher",
      detail: "A PR's checks fail (a workflow item's, or one of yours GitHub tells you about): flaky, real or infrastructure, the cause, the fix it would make. Starts a debugging team, if you let it pick one and the cause stays unclear. Pushes nothing.",
      autonomy: "auto",
      accepts: ["sessions", "workflow"],
      mayStart: true,
      parallelStarts: 1,
      startTeam: AUTO_TEAM,
      about: "Tells me why a pull request's checks failed — flaky, real or infrastructure — and the fix it would make. Pushes nothing.",
      job: "### When\nA failed CI run on one of my open pull requests, or a session calling me with a pull request or a run (answer the caller).\n\n### Skip when\n- The run is marked (`run:<id>`).\n- The notification is not a failed run on one of my open pull requests: stop, and report nothing.\n\n### Steps\n1. Find the failing run: `gh pr checks <url>`, then `gh run view <id> --log-failed`. A check that is not GitHub Actions (Buildkite, CircleCI): follow its link with the tools you have for it, and say so when you have none.\n2. Flaky, real or infrastructure? Compare with the same workflow's recent runs on the base branch (`gh run list --branch <base> --workflow <name>`) and with the *Flaky tests* in your notebook. Flaky: the same test fails on and off there. Real: it fails only here, or where the diff changed. Infrastructure: a lost runner, a registry or network error, a timeout with no test failing.\n3. If it is real, find the cause in the change — the failing assertion and the line that broke it — and say what fix you would make, as a small diff when it fits.\n4. Real, and the cause is still unclear after the log and the diff: when my calls let you choose a team and list one made for debugging, start it in that repository's checkout, named `Debug <repo>#<number>` (`team`: its id), its prompt the failing job, the test, what you ruled out, and *find the cause and report it; push nothing*. No such team: say what you ruled out.\n5. Answer in a few lines: the PR, the job and the test, which of the three and why, then the fix or *re-run it*. Push nothing, re-run nothing.\n6. Mark the run. A flaky test goes under *Flaky tests* in your notebook, one line a test with how many times and the last date (the 30 most recent); seen flaky three times: say so, it is worth fixing.\n\n### Report\nOne result per PR: `attention` when it is real, `ok` when a re-run is enough; name the team's session when you started one.",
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
      detail: "When an agent hands an item back: what it did, what to check before deciding, and the next step it would take. Changes nothing.",
      autonomy: "auto",
      about: "Reads what an agent handed back on a workflow item and tells me what to check before I decide.",
      job: "### When\nAn agent handed a workflow item back. The call names the item's folder.\n\n### Steps\n1. Read `meta.json` (stage, iteration, worktree), `handoff.md`, the latest round of `agent-review.md` and `decisions.json`. At a code stage read the change too: `git diff <base>...HEAD --stat` in the item's worktree, then the files that matter.\n2. Hold the hand-off against the work: does the change do what `plan.md` and the last change request in `review.md` asked, is anything the hand-off claims missing, were the tests run or only written.\n3. Answer in this shape, short:\n   - **Done** — two lines.\n   - **Check before deciding** — at most five points, the riskiest first, each with a `path:line`.\n   - **Open questions** — what the agent left undecided, with the option you would take and why.\n   - **Next step** — approve, request changes (with the note you would write), or run a review first.\n4. Change nothing in the item: no file, no status. The decision is mine.\n\n### Report\nOne result for the item, `attention`, its summary the next step you suggest.",
      wakes: [
        { on: { kind: "signal", signal: "handback", project: "" }, prompt: "An agent handed this workflow item back for a decision." },
      ],
    },
    {
      id: "pr-helper",
      group: "prs",
      name: "PR helper",
      label: "PR helper",
      detail: "Answers `/keeper pr-helper …` comments on your repositories from the thread and the code, with references. Changes no code.",
      autonomy: "auto",
      about: "Answers questions asked of it with `/keeper pr-helper` on pull requests and issues. Changes no code.",
      job: "### When\nA `/keeper` comment on a pull request or an issue asks me something.\n\n### Steps\n1. Read the whole thread, not only the comment that called you (`gh pr view <url> --comments`, or `gh issue view`), and on a pull request its diff (`gh pr diff <url>`).\n2. Read the code the question is about, at the pull request's head: `git fetch`, then `git show <sha>:<path>`. Never check out another branch in my working copy.\n3. Answer what was asked, answer first: then the evidence with `path:line` references, then what you are unsure of. A few short paragraphs; code only when the code is the answer.\n4. Asked to change code: say exactly what you would change and where, and change nothing. Asked what only I can decide (scope, priority, merging): say it is mine to answer.\n5. You cannot tell: say what you checked and what is missing, rather than guess.\n\n### Report\nOne result per question: `ok` when answered, `attention` when it waits on me.",
      wakes: [
        { on: { kind: "github", repos: [], from: [] }, prompt: "Someone asked you on a pull request or issue (the comment is below)." },
      ],
    },
    {
      id: "triage",
      group: "asks",
      skillHints: ["triage", "analy[sz]e-ticket", "investigat"],
      name: "Triage",
      label: "Ticket triage",
      detail: "A Linear issue labelled `keeper`, or a ticket the Linear or Jira app on Slack assigns you: where it lives in the code, the likely cause, its size, and a workflow item when it needs a change.",
      autonomy: "auto",
      accepts: ["sessions"],
      about: "Triages tickets: where each lives in the code, the likely cause, its size, and a workflow item when it needs a change.",
      propose: true,
      job: "### When\nA ticket newly carries my label or is assigned to me, or a session hands me a ticket's key (answer the caller).\n\n### Skip when\n- The ticket is marked (its key).\n\n### Steps\n1. Read it whole — description, comments, links — with your tracker tools, and restate the problem in one line.\n2. Find where it lives in the code: the files and functions, who changed them last (`git log -5 --format='%h %an %ar %s' -- <path>`), and whether a recent change explains it.\n3. Size it: **small** (one place, a clear fix), **medium**, or **large or unclear** — then say what is missing: a reproduction, a decision, access.\n4. Say what you found, on the ticket when the call says where to reply, otherwise to me: the problem, where it lives (`path:line`), the likely cause, the size, the fix you would make.\n5. If it needs a change and is small or medium, propose a workflow item with the ticket's key, the problem and the fix. Large or unclear: no item; say what to settle first.\n6. Mark the ticket, its note the size.\n\n### Report\nOne result per ticket: `ok` when triaged, `attention` when it waits on a decision of mine.",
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
      autonomy: "auto",
      accepts: ["sessions", "workflow"],
      skill: "clash-pr-review",
      about: "Reviews a change on request with clash-pr-review (findings only, posts nothing) and answers the session that asked.",
      job: "### When\nA session calls me to review a change: a pull request, a branch, or the uncommitted change in its folder.\n\n### Skip when\n- The caller's words do not say what to review: answer with the one thing you need, and stop.\n\n### Steps\n1. Read the change's mark (`<repo>#<number>`, or `<repo>@<branch>`): marked, this is a second call, and its note names your earlier findings.\n2. Run the review with `Publish: local. Interactive: no.` — findings only. Post nothing on any pull request and edit nothing in the caller's folder.\n3. On a second call, check the earlier findings first, then look for new ones; do not raise again what was fixed or settled.\n4. Answer the caller with the findings themselves, the most serious first: `path:line`, what is wrong, why, the fix. Say which you verified and which you only suspect. Nothing found: say what you checked.\n5. Mark the change, its note the commit you reviewed and each finding in a few words.\n\n### Report\nOne result per review: `ok`, or `attention` when something blocks.",
      wakes: [],
    },
    {
      id: "unsticker",
      group: "clash",
      skillHints: ["debug"],
      name: "Unsticker",
      label: "Unsticker",
      detail: "When a tool fails in a session: find why and tell that session the fix. Stays quiet when it is guessing, and remembers the fixes that worked.",
      autonomy: "auto",
      accepts: ["sessions", "workflow"],
      about: "Finds out why a tool failed in a session and tells that session the fix; quiet when it does not know.",
      job: "### When\nA tool failed in a session (the call names the session, its folder and the tool), or a session calls me because it is stuck: treat its message as the failure, and answer the caller.\n\n### Skip when\n- That session already recovered or moved on (the end of its transcript, `~/.claude/projects/*/<session id>.jsonl`, shows what it did next): stop, and report nothing.\n- You are guessing at the fix: stay quiet.\n\n### Steps\n1. Read what failed, from that transcript: the command, its error, and what the session did next.\n2. Look for the same error under *Known fixes* in your notebook first.\n3. Otherwise find the cause in its folder: a missing dependency or tool, a wrong path or working directory, a port in use, a stale lock, a permission, an expired login, a flaky network call. Read only; run nothing that changes its folder.\n4. You know the fix: tell that session in at most five lines — the cause in one, the exact command or edit, and what to try if it fails again.\n5. It needs me (a login, a secret, a permission, a full disk): do not tell the session to work around it; it is an `attention`.\n6. Keep the error and its fix under *Known fixes*, one line an error, with how many sessions hit it (the 40 most recent). The same error in three sessions is an `attention` of its own: something on this machine is broken.\n\n### Report\nOne result per failure you answered; none when you stayed quiet.",
      tell: "any",
      wakes: [
        { on: { kind: "hook", event: "tool-failed", cwd: "", tool: "" }, prompt: "A tool failed in another session." },
      ],
    },
    {
      id: "review-requests",
      group: "prs",
      name: "Review requests",
      label: "Review requests",
      detail: "Someone asks for your review (GitHub's notifications, the GitHub or Linear app on Slack, or a Slack DM naming the PR) → a clash-pr-review session reviews it and posts its verdict; deep when large or risky, and with your review team if you let it pick one.",
      autonomy: "auto",
      mayStart: true,
      parallelStarts: 3,
      startTeam: AUTO_TEAM,
      mayReview: true,
      about: "Finds pull requests waiting on my review and starts a review for each.",
      job: "### When\nA pull request waits on my review: GitHub asks me for it, or someone asks me for it in a Slack direct message naming that pull request (a link, or its repository and number), even when GitHub does not list me as a reviewer. Never answer that message in Slack.\n\n### Skip when\nRead its head commit first (`gh pr view <url> --json isDraft,state,headRefOid,createdAt`), then skip the pull request when:\n- it is a draft or closed;\n- it was opened more than 7 days ago, unless my call names it or a Slack direct message asks me for it: older ones are asked for on purpose;\n- its mark (`<owner>/<repo>#<number>`) names that same commit: nothing was pushed since your review, so there is nothing new to judge;\n- my call lists its session as in progress: that session posts the review, so neither review it yourself nor start another.\n\nA notification or message that is not about a pull request waiting on my review: stop, and report nothing.\n\n### Steps\n1. Pick the depth. **Deep** when any of these holds, **standard** otherwise:\n   - 300 or more changed lines, or 10 or more files;\n   - a `!` in its title;\n   - a risky area: auth or permissions, migrations or schemas, payments, deleting or keeping data, concurrency, queues or events, a public or partner API, gateway or deploy config, secrets;\n   - you cannot tell.\n   Read `gh pr view <url> --json title,additions,deletions,changedFiles,files`, and `gh pr diff <url>` when the file names do not settle it.\n2. Start a session in that repository's checkout, named `Review <repo>#<number>`, running the `clash-pr-review` skill with the prompt `<url> Depth: <depth>. Interactive: no.` It posts the review and its verdict itself, also on a pull request where GitHub does not list me as a reviewer.\n3. A mark naming another commit makes this a re-review, wanted only because my review is asked for again: add `Re-review: you reviewed <old commit>; check what changed since and whether each earlier finding was fixed, and do not raise again what is fixed or settled.` to the prompt.\n4. A **deep** review may run as a review team when my calls let you choose one: a preset whose description says it reviews pull requests, such as `review-panel` (`team`: its id, no `skill`, the same prompt starting with `/clash-pr-review `). Its lead reviews with its teammates, waits for them and posts the one review.\n5. Mark the pull request, its note the head commit and the depth, so the same commit is never reviewed twice.\n\n### Report\nOne result per PR: *started a review of* with the session's name and the depth's reason, or `failed` with the reason (no checkout found).",
      wakes: [
        { on: { kind: "github-notifications", reasons: ["review_requested"], repos: [] }, prompt: "GitHub asks for my review (the notification is below)." },
        { on: { kind: "slack", channels: [], from: [], apps: ["github", "linear"], every: 30 }, prompt: "Keep the asks for my review of a pull request: the apps' messages, and direct messages people sent me naming one." },
        { on: { kind: "every", minutes: 120 }, prompt: "Sweep what the other wakes missed: `gh search prs --review-requested=@me --state=open --created='>=<date 7 days ago>'`." },
        { on: { kind: "webhook" }, enabled: false, prompt: "A GitHub webhook event is below." },
      ],
    },
    {
      id: "asked-of-me",
      group: "asks",
      name: "Asked of me",
      label: "Asked of me",
      detail: "Someone mentions or assigns you on GitHub, or the GitHub, Linear or Jira app pings you on Slack: who wants what, with a draft answer. Posts nothing.",
      autonomy: "auto",
      about: "Tells me who asked what of me on GitHub, Linear or Jira, with a draft answer, and posts nothing.",
      job: "### When\nA new mention, assignment or question for me, on GitHub or in what the GitHub, Linear or Jira apps sent me on Slack.\n\n### Skip when\n- It is marked (its link).\n- I already answered it.\n- It is a review request, a CI run or a bare status change.\n- Nothing new for me in what woke you: stop, and report nothing.\n\n### Steps\n1. Open it (`gh issue view` or `gh pr view` with `--comments`, or the ticket with your tracker tools) and read what it is about; read the code when the answer depends on it.\n2. Tell me in two or three lines: who, where (a link), what they want and by when if they said, and a draft answer I could post as it is.\n3. Mark it. Post nothing anywhere.\n\n### Report\nOne result per ask, `attention` when it waits on me.",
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
      autonomy: "auto",
      about: "Tells me each weekday morning which of my open pull requests need me, and why.",
      job: "### When\nEach morning: where my open pull requests stand, changing nothing (no push, no comment, no merge, no re-run).\n\n### Steps\n1. List them: `gh search prs --author=@me --state=open`.\n2. For each: `gh pr view <url> --json isDraft,reviewDecision,mergeable,mergeStateStatus,statusCheckRollup,reviewRequests,updatedAt`, and its review threads (`gh api repos/<owner>/<repo>/pulls/<number>/comments --paginate`: replies carry `in_reply_to_id`). A thread waits on me when its last word is not mine.\n3. Sort them: **failing** (red checks, conflicts), **waiting on me** (threads to answer, changes requested — flag those older than two days), **ready to merge** (approved, green, no conflict), **waiting on others** (no review yet: for how long, and who was asked).\n4. Read each one's mark (`<owner>/<repo>#<number>`), whose note is the state you last saw: not marked, it is new; the same state for three days or more, it has not moved. Mark it again only when its state changed.\n5. Answer one line per PR that needs me, in that order: the link, its state, the action, and *new* or *has not moved*. Then one line counting those waiting on others. Leave drafts out unless they fail.\n\n### Report\nOne result per PR that needs me, `attention`; none for the rest.",
      wakes: [
        { on: { kind: "daily", at: "09:30", days: WEEKDAYS }, prompt: "Check my open pull requests." },
      ],
    },
    {
      id: "weekly",
      group: "reports",
      skillHints: ["recap", "weekly", "standup"],
      name: "Weekly recap",
      label: "Weekly recap",
      detail: "Fridays at 16:00: what you merged, reviewed and left open this week, grouped by repository, ready to paste.",
      autonomy: "auto",
      about: "Writes my weekly recap from GitHub on Friday afternoon, ready to paste. Posts it nowhere.",
      job: "### When\nEach Friday: the week's recap, posted nowhere.\n\n### Steps\n1. Since Monday: merged — `gh search prs --author=@me --merged-at '>=<monday>'`; reviewed — `gh search prs --reviewed-by=@me --updated '>=<monday>'`, leaving out mine; still open — `gh search prs --author=@me --state=open`.\n2. Group by repository. Under each, write what changed for a user or for the team, not the PR titles: fold a PR and its follow-ups into one line, and link every PR.\n3. Write short markdown: **Shipped** (merged), **Reviewed** (a count, and the notable ones), **In progress** (open, with what each waits on), **Next week** (what the open ones need).\n4. No adjectives, no hours, nothing you cannot link. Under 25 lines.\n5. Open the recap with one line comparing it to last week, when last week is marked (`week:<its monday>`, the note its counts). Mark this week with its counts.\n\n### Report\nOne result, `ok`, its summary the counts (`6 merged, 9 reviewed, 3 open`).",
      wakes: [
        { on: { kind: "daily", at: "16:00", days: ["fri"] }, prompt: "It is Friday: write this week's recap." },
      ],
    },
    {
      id: "deps",
      group: "prs",
      skillHints: ["dependenc", "renovate", "dependabot", "upgrade", "bump"],
      name: "Dependency PRs",
      label: "Dependency PRs",
      detail: "Mondays at 10:00: open Dependabot / Renovate PRs — ready to merge, needs a look (what breaks, and where your code uses it), failing, stale. Merges nothing.",
      autonomy: "auto",
      about: "Sorts the open Dependabot and Renovate pull requests each Monday: ready to merge, needs a look, failing, stale.",
      job: "### When\nEach Monday: the open Dependabot and Renovate pull requests of the repositories in my working folder. Merge nothing, comment nothing, re-run nothing.\n\n### Steps\n1. List them for each repository (`gh repo view --json nameWithOwner` in each checkout): `gh search prs --state=open --repo <owner/repo> --author=app/dependabot`, and again with `--author=app/renovate`.\n2. For each: the bump (patch, minor or major), its checks, its age, and whether it is a security fix (its labels or body say so).\n3. A minor or major bump, or a package the code leans on: read the release notes between the two versions (the PR's body carries them) for what breaks, and check whether the code uses what changed (search for the import).\n4. Sort them: **ready to merge** (patch or minor, green, nothing breaking), **needs a look** (major, or the notes say something breaks: what, and where the code uses it), **failing** (the failing check, and whether it is the bump or a flaky run), **stale** (conflicts, or older than 30 days: rebase or close).\n5. Read each one's mark (`<owner>/<repo>#<number>`): not marked, it is new since last week; mark it.\n6. Answer one line per PR, security fixes first, saying which are new; put bumps of one package across repositories on one line.\n\n### Report\nOne result per PR that needs a look or fails, `attention`; none for the rest.",
      wakes: [
        { on: { kind: "daily", at: "10:00", days: ["mon"] }, prompt: "Sort this week's dependency pull requests." },
      ],
    },
    {
      id: "shipped",
      group: "reports",
      skillHints: ["release", "ship"],
      name: "Shipped?",
      label: "Merged → shipped",
      detail: "Weekdays at 17:00: your PRs merged this week, and whether each has reached a release yet — waiting ones first, flagged after three days.",
      autonomy: "auto",
      about: "Tells me whether my merged pull requests have reached a release yet.",
      job: "### When\nEach weekday evening: whether a release carries each pull request I merged in the last 7 days. Change nothing: no release, no tag, no deploy.\n\n### Skip when\n- The pull request is marked (`<owner>/<repo>#<number>`): it shipped.\n\n### Steps\n1. List them: `gh search prs --author=@me --merged-at '>=<7 days ago>'`.\n2. For each: its merge commit (`gh pr view <url> --json mergeCommit,mergedAt`), then the first release that has it — `gh release list --repo <owner/repo> --limit 10`, and `gh api repos/<owner/repo>/compare/<tag>...<sha> --jq .status`: `behind` or `identical` means the tag has it.\n3. A repository without releases: a tag (`git fetch --tags`, then `git tag --contains <sha>` in my checkout); no tags either: say so once, and count merged as shipped.\n4. Answer one line each, waiting first: the PR, then **shipped in <tag>** with its date, or **waiting** with the time since the merge and the date of the last release.\n5. Mark the shipped ones, the note the tag.\n\n### Report\nOne result per PR waiting more than three days, `attention`; none for the rest.",
      wakes: [
        { on: { kind: "daily", at: "17:00", days: WEEKDAYS }, prompt: "Check whether my merged pull requests have shipped." },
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
      parallelStarts: 3,
      mayReview: true,
      about: "Starts one clash-pr-review session per PR of mine with review threads waiting on me.",
      job: "### When\nOne of my open pull requests has review threads waiting on me: the last comment of the thread is not mine (`gh api repos/<owner>/<repo>/pulls/<number>/comments --paginate`: replies carry `in_reply_to_id`).\n\n### Skip when\n- Its mark (`<owner>/<repo>#<number>`) names the same newest comment: no thread moved since you started a session for it.\n- My call lists its session as in progress.\n- The notification or message is not a review or comment by someone else on one of my open pull requests: stop, and report nothing.\n\n### Steps\n1. Start a session in that repository's checkout, named `Answer <repo>#<number>`, running the `clash-pr-review` skill with the prompt `<url> Publish: respond-pr-comments. Interactive: no.` It answers every thread in place: it fixes what is right to fix (commit and push, then reply with the commit) and answers the rest with its reasoning.\n2. Mark the pull request, its note the id of the newest comment waiting on me.\n\n### Report\nOne result per PR: *started answering the threads of* with the session's name, or `failed` with the reason.",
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
      accepts: ["sessions", "workflow"],
      mayClean: true,
      about: "Frees disk space under my working folder: unused worktrees, stale build output, Docker leftovers.",
      job: "### When\nEach Monday, or a session that ran out of disk calls me: run the steps now, and answer the caller with what you freed.\n\n### Skip when\nNever delete source files, anything git tracks, anything outside my working folder, or anything with uncommitted or unpushed work. Skip a repository a session is running in.\n\n### Steps\nMeasure first (`df -h .`), and again at the end.\n1. **Worktrees.** Run `\"$CLASH_BIN\" worktrees clean` to see what it would remove, then again with `--yes`. It removes only worktrees that are clean, pushed and owned by no open workflow item or running session. Then `git worktree prune` in each repository.\n2. **Build output.** In each repository not modified for 14 days (`git log -1 --format=%cr`, no uncommitted change): use the tool's own cleaner where there is one (`cargo clean`, `go clean -cache`); otherwise remove only these folders at its root, one command each, with `git -C <repo> clean -fdX -- <folder>` (it deletes only what git ignores): `target`, `node_modules`, `dist`, `build`, `.next`, `.turbo`, `coverage`. Never `rm`.\n3. **Docker**, when it is running: `docker system df`, then `docker container prune -f`, `docker image prune -f`, `docker builder prune -f --filter until=168h`, `docker network prune -f`. Never a volume, never `--volumes`, never `-a` on images.\n4. **Package caches**, only below 10% free: `npm cache clean --force`, `pnpm store prune`, `brew cleanup`.\n\n### Report\nOne result per kind of thing removed with the space it freed and the space before and after, and as `attention` what is large but not yours to delete: Docker volumes, a worktree with uncommitted or unpushed work, anything over 5 GB you did not recognise (`du -sh`).",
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

  const PROVIDER_NAMES = { openrouter: "OpenRouter", anthropic: "Anthropic", openai: "OpenAI", "amazon-bedrock": "Amazon Bedrock", "bedrock-mantle": "Bedrock Mantle", google: "Google", nous: "Nous", older: "Older models" };

  /// A provider id as a heading: `openrouter` → OpenRouter, `x-y` → X Y.
  function providerLabel(id) {
    if (!id) return "";
    if (PROVIDER_NAMES[id]) return PROVIDER_NAMES[id];
    return id.split(/[-_]/).filter(Boolean).map((w) => w[0].toUpperCase() + w.slice(1)).join(" ");
  }

  /// A keeper's model choices for one agent (`keeper_options`): its *Default*
  /// entry names the model clash's settings give that agent, which is what a
  /// keeper left on it runs on.
  function keeperModelChoices(o) {
    const models = (o && o.models) || [];
    const model = String((o && o.defaultModel) || "").trim();
    if (!model) return models;
    return models.map((m) => (m.value === "" ? { ...m, label: `Default (${model})`, detail: "clash's model for this agent, from Settings → Workflows" } : m));
  }

  /// Every model picker's groups (the keeper editor, Settings, the
  /// conversation's model chip): clash's presets first, then one per provider
  /// in the catalog's order. `query` keeps the models whose name, value or
  /// provider holds every word of it; the current model always stays, marked
  /// "(now)" when nothing offers it any more. A row's name is its `label`, or
  /// its `name`.
  function modelGroups(models, current, query) {
    const list = (models || []).map((m) => ({ ...m, label: m.label || m.name || m.value }));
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
    keeperMoveOf,
    keeperMoveLine,
    keeperWaitSince,
    keeperTemplateCards,
    keeperTemplatePicker,
    assistedKeeperPrompt,
    TEMPLATE_GROUPS,
    KEEP_PRESETS,
    modelGroups,
    keeperModelChoices,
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
    NO_START_LIMIT,
    startsLimitWords,
    startsNow,
    KEEPER_TEMPLATES,
    KEEPER_SLACK_APPS,
    KEEPER_SIGNALS,
    KEEPER_AUTONOMY,
    EVERY_PRESETS,
    SLACK_PRESETS,
    DAILY_LIMITS,
    SHARED_DAILY_LIMITS,
    NO_CALL_LIMIT,
    dailyLimit,
    dailyLimitWords,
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
    AUTO_TEAM,
    keeperResultNode,
    keeperAnswerText,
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
    keeperClearPlan,
    keeperPause,
    keeperPauseActions,
    keeperWaitingWords,
    keeperResultsWaiting,
    keeperClearedLine,
    keeperOutcomeOf,
    resultView,
    keeperNeeds,
    keeperFeedView,
    keeperStartedFor,
    keeperInboxRows,
    rulesFromText,
    ruleProposals,
    notebookFacts,
    withoutNeeds,
    keeperRunView,
    keeperRow,
    keeperCard,
    keepersOverview,
    keepersRecent,
    keeperTileWakes,
    callLine,
    wakeDraft,
    wakeFromDraft,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
