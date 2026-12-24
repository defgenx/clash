// Status vocabulary, relative times and HTML escaping shared by the desktop
// GUI and the phone page (gui/dist/remote/), so both read the same.
(function () {
  "use strict";

  // Mirror of SessionStatus serde values (Stashed -> "idle", Done -> "done").
  // Same status vocabulary as the TUI (src/adapters/format.rs).
  function statusInfo(s) {
    if (s.is_running || s.status === "Starting") {
      switch (s.status) {
        case "Prompting":
          return { cls: "prompting", icon: "◆", label: "PROMPTING" };
        case "Waiting": {
          const bg = backgroundWords(s.background);
          if (bg) return { cls: "background", icon: "◐", label: "BACKGROUND", detail: `At its prompt; ${bg} still running` };
          return { cls: "waiting", icon: "◉", label: "WAITING", detail: "At its prompt, waiting for you" };
        }
        case "Thinking":
          return { cls: "thinking", icon: "◉", label: "THINKING" };
        case "Starting":
          return { cls: "starting", icon: "◔", label: "STARTING" };
        default:
          return { cls: "running", icon: "⟳", label: "RUNNING" };
      }
    }
    if (s.status === "Errored") return { cls: "errored", icon: "✗", label: "ERRORED" };
    if (s.status === "idle") return { cls: "stashed", icon: "○", label: "STASHED" };
    return { cls: "done", icon: "✓", label: "DONE" };
  }

  /// `1 shell, 2 background tasks, 2 teammates`; "" for none
  /// (`Session.background`). `background_words` in src/adapters/format.rs.
  function backgroundWords(bg) {
    if (!bg) return "";
    const part = (n, one, many) => (n > 0 ? `${n} ${n === 1 ? one : many}` : null);
    return [
      part(Number(bg.shells) || 0, "shell", "shells"),
      part(Number(bg.tasks) || 0, "background task", "background tasks"),
      part(Number(bg.teammates) || 0, "teammate", "teammates"),
    ].filter(Boolean).join(", ");
  }

  function statusClass(s) {
    return statusInfo(s).cls;
  }

  function displayName(s) {
    return s.name || s.summary || s.first_prompt || s.id.slice(0, 8);
  }

  function wfStatusInfo(status) {
    switch (status) {
      case "draft":
        return { cls: "wf-draft", icon: "○", label: "DRAFT" };
      case "planning":
        return { cls: "wf-active", icon: "◔", label: "PLANNING" };
      case "plan-review":
        return { cls: "wf-review", icon: "◆", label: "PLAN REVIEW" };
      case "changes-requested":
        return { cls: "wf-changes", icon: "↺", label: "CHANGES REQUESTED" };
      case "implementing":
        return { cls: "wf-active", icon: "⟳", label: "IMPLEMENTING" };
      case "reviewing":
        return { cls: "wf-active", icon: "⌕", label: "REVIEWING" };
      case "diff-review":
        return { cls: "wf-review", icon: "◆", label: "DIFF REVIEW" };
      case "pr-draft":
        return { cls: "wf-pr", icon: "⇄", label: "PR DRAFT" };
      case "pr-ready":
        return { cls: "wf-pr-ready", icon: "⇄", label: "PR READY" };
      case "done":
        return { cls: "wf-done", icon: "✓", label: "DONE" };
      case "abandoned":
        return { cls: "wf-dead", icon: "⌀", label: "ABANDONED" };
      default:
        return { cls: "wf-draft", icon: "?", label: String(status || "?").toUpperCase() };
    }
  }

  /// A session's row in words: its tone (the orb's colour and motion) and a
  /// sentence, `say` then `more`, saying where it stands. Both pages' rows.
  function sessionLine(s, now = Date.now()) {
    if (s.source === "Wild") return { tone: "wild", say: "Runs outside clash", more: "click to take over" };
    if (s.is_running || s.status === "Starting") {
      switch (s.status) {
        case "Prompting":
          return { tone: "ask", say: "Needs your answer", more: "" };
        case "Thinking":
          return { tone: "think", say: "Thinking", more: "" };
        case "Starting":
          return { tone: "work", say: "Starting up", more: "" };
        case "Waiting": {
          const bg = backgroundWords(s.background);
          return { tone: "turn", say: "Your turn", more: bg ? `${bg} still running` : "" };
        }
        default:
          return { tone: "work", say: "Working", more: "" };
      }
    }
    if (s.status === "Errored") {
      const l = usageLimit(s, now);
      return { tone: "err", say: l ? "Hit its usage limit" : "Stopped on an error", more: l && l.resetsAt ? `resets ${new Date(l.resetsAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}` : "" };
    }
    if (s.status === "idle") return { tone: "sleep", say: "Asleep", more: "opening it resumes it" };
    return { tone: "done", say: "Done", more: "" };
  }

  /// A workflow item's row in words, as [`sessionLine`]: whose move it is.
  function wfLine(item) {
    const status = item.meta && item.meta.status;
    const working = ["planning", "implementing", "reviewing"].includes(status);
    if (working && item.agentAlive === false) return { tone: "err", say: "Its agent is gone", more: "relaunch it from the item" };
    const L = {
      draft: ["sleep", "Not started"],
      planning: ["work", "Being planned"],
      "plan-review": ["ask", "Plan waits for your review"],
      "changes-requested": ["turn", "Changes queued for the next round"],
      implementing: ["work", "Being built"],
      reviewing: ["think", "An agent is reviewing it"],
      "diff-review": ["ask", "Changes wait for your review"],
      "pr-draft": ["turn", "Draft PR open"],
      "pr-ready": ["pr", "PR ready for review"],
      done: ["done", "Done"],
      abandoned: ["done", "Abandoned"],
    }[status] || ["sleep", String(status || "unknown")];
    return { tone: L[0], say: L[1], more: "" };
  }

  /// How long ago `at` was, for a narrow row: `now`, `4m`, `3h`, `2d`, `5mo`,
  /// `1y`; "" when unknown. `at`: epoch millis, ISO, or a session's local
  /// `YYYY-MM-DD HH:MM` (`Session.last_modified`).
  function shortAgo(at, now = Date.now()) {
    const t = stampOf(at);
    if (!t) return "";
    const m = Math.max(0, Math.floor((now - t) / 60000));
    if (m < 1) return "now";
    if (m < 60) return `${m}m`;
    if (m < 1440) return `${Math.floor(m / 60)}h`;
    const d = Math.floor(m / 1440);
    if (d < 30) return `${d}d`;
    if (d < 365) return `${Math.floor(d / 30)}mo`;
    return `${Math.floor(d / 365)}y`;
  }

  /// `at` as epoch millis: epoch millis, ISO, or a session's local
  /// `YYYY-MM-DD HH:MM` (`Session.last_modified`); 0 when unknown.
  function stampOf(at) {
    const t = typeof at === "number" ? at : Date.parse(String(at || "").replace(" ", "T"));
    return Number.isFinite(t) && t > 0 ? t : 0;
  }

  /// Whose move a row is: `you` (it waits on you), `them` (an agent is on it)
  /// or `rest`. A session's comes from its `sessionLine` tone.
  const MOVE_OF_TONE = { ask: "you", err: "you", turn: "you", work: "them", think: "them", wild: "them", sleep: "rest", done: "rest", pr: "rest" };
  function moveOf(s, now = Date.now()) {
    const tone = sessionLine(s, now).tone;
    // A keeper at its prompt waits for its next call, not for you.
    if (tone === "turn" && s.keeper) return "rest";
    return MOVE_OF_TONE[tone] || "rest";
  }

  /// A sidebar's sessions by whose move they are, empty sections left out:
  /// YOUR MOVE (a question, then an error, then a finished turn; the longest
  /// wait first inside each), THEIR MOVE, AT REST. Both pages' sidebars.
  const YOUR_MOVE_ORDER = ["ask", "err", "turn"];
  const MOVE_SECTIONS = [
    ["you", "YOUR MOVE"],
    ["them", "THEIR MOVE"],
    ["rest", "AT REST"],
  ];
  function moveSections(sessions, now = Date.now()) {
    const by = { you: [], them: [], rest: [] };
    for (const s of sessions || []) by[moveOf(s, now)].push(s);
    const rank = (s) => YOUR_MOVE_ORDER.indexOf(sessionLine(s, now).tone);
    by.you.sort((a, b) => rank(a) - rank(b) || stampOf(a.last_modified) - stampOf(b.last_modified));
    return MOVE_SECTIONS.filter(([m]) => by[m].length).map(([move, label]) => ({ move, label, rows: by[move] }));
  }

  /// A workflow item's move: a decision or a lost agent is yours, a round in
  /// flight is theirs, anything else rests.
  function wfMoveOf(item) {
    const t = wfLine(item).tone;
    // Queued changes wait on your click to launch the round (wf-board.js says the same).
    if (t === "ask" || t === "err" || (item.meta && item.meta.status) === "changes-requested") return "you";
    return t === "work" || t === "think" ? "them" : "rest";
  }

  /// The item page's "whose move" line: `move`, its `label`, the item's
  /// sentence (`wfLine`) and, on your move, since when it waits (epoch ms).
  function wfMoveLine(item) {
    const move = wfMoveOf(item);
    const label = { you: "Your move", them: "Their move", rest: "At rest" }[move];
    return { move, label, say: wfLine(item).say, since: move === "you" ? stampOf(item.meta && item.meta.updatedAt) : 0 };
  }

  /// How hot a wait that began at `since` reads at `now`: 0.3 when it just
  /// began, rising to 1 at `HEAT_FULL_MS`; 0.3 when unknown.
  const HEAT_FULL_MS = 15 * 60000;
  function heatOf(since, now = Date.now()) {
    const t = stampOf(since);
    if (!t) return 0.3;
    return Math.round(Math.min(1, 0.3 + (0.7 * Math.max(0, now - t)) / HEAT_FULL_MS) * 100) / 100;
  }

  /// Where the work is: how many rows wait on you and on the agents, and
  /// since when the oldest of yours waits (epoch millis, 0 for none). `items`:
  /// workflow items, counted by `wfMoveOf` (their wait starts at `updatedAt`).
  function balanceOf(sessions, items = [], now = Date.now()) {
    let you = 0;
    let them = 0;
    let oldest = 0;
    const mine = (t) => {
      you++;
      if (t && (!oldest || t < oldest)) oldest = t;
    };
    for (const s of sessions || []) {
      const m = moveOf(s, now);
      if (m === "you") mine(stampOf(s.last_modified));
      else if (m === "them" && s.source !== "Wild") them++;
    }
    for (const i of items || []) {
      const m = wfMoveOf(i);
      if (m === "you") mine(stampOf(i.meta && i.meta.updatedAt));
      else if (m === "them") them++;
    }
    return { you, them, oldest };
  }

  /// How long ago `at` (epoch millis or an ISO stamp) was: "just now",
  /// "5 min ago", "3 h ago", "2 d ago", "4 mo ago", "1 y ago"; "" when
  /// unknown. The one relative time of both pages; the TUI's is
  /// `application::time_words::ago` in the same words.
  function agoWords(at, now = Date.now()) {
    const t = typeof at === "number" ? at : Date.parse(at || "");
    if (!Number.isFinite(t) || t <= 0) return "";
    const s = Math.max(0, Math.floor((now - t) / 1000));
    if (s < 60) return "just now";
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
    const d = Math.floor(s / 86400);
    if (d < 30) return `${d} d ago`;
    if (d < 365) return `${Math.floor(d / 30)} mo ago`;
    return `${Math.floor(d / 365)} y ago`;
  }

  /// `21 s`, `4 min`, `2 h 5 min`.
  function runDuration(ms) {
    const s = Math.max(0, Math.round(ms / 1000));
    if (s < 60) return `${s} s`;
    const m = Math.round(s / 60);
    if (m < 60) return `${m} min`;
    return `${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
  }

  /// A transcript step in one line: a command by what the agent said it is
  /// for, when it said so, else its verb and object. `current`: it is the
  /// step under way. `step_line` in src/application/activity.rs.
  function stepLine(step, current) {
    if (!step) return "";
    if (step.kind !== "say" && String(step.what || "").startsWith("`") && step.detail) return step.detail;
    return `${current ? step.doing : step.done} ${step.what || ""}`.trim();
  }

  /// What goes beside [`stepLine`]: the command itself when the line is its
  /// description, else the step's detail — never a text's whole body.
  function stepAside(step) {
    if (!step || step.kind === "say") return "";
    if (String(step.what || "").startsWith("`") && step.detail) return step.what;
    return step.detail || "";
  }

  /// The provider usage limit `s` stopped on, while it holds at `now`; null
  /// otherwise. `usage_limit::active` in src/application/usage_limit.rs.
  function usageLimit(s, now = Date.now()) {
    const l = s && s.limit;
    if (!l || !l.message) return null;
    return !l.resetsAt || l.resetsAt > now ? l : null;
  }

  /// Kept clear of the reset itself: `prompt_queue::RESET_MARGIN_MS`.
  const RESET_MARGIN_MS = 60000;

  /// When a running session's follow-ups go in again (epoch ms) while its
  /// usage limit has a known reset ahead; 0 otherwise. `prompt_queue::held_until`.
  function limitHold(s, now = Date.now()) {
    const l = s && s.is_running ? s.limit : null;
    const until = l && l.resetsAt ? l.resetsAt + RESET_MARGIN_MS : 0;
    return until > now ? until : 0;
  }

  /// A time to come, short: the hour today, the day too when it is another one.
  function clockWords(at, now = Date.now()) {
    const t = new Date(at);
    const hour = t.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    return t.toDateString() === new Date(now).toDateString() ? hour : `${t.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" })}, ${hour}`;
  }

  /// Text made safe for HTML, in element content and in attribute values
  /// alike. The one escaper of both pages.
  function escapeHtml(s) {
    return String(s)
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;")
      .replaceAll("'", "&#39;");
  }

  const api = { statusInfo, statusClass, backgroundWords, displayName, wfStatusInfo, sessionLine, wfLine, shortAgo, stampOf, moveOf, moveSections, MOVE_SECTIONS, wfMoveOf, wfMoveLine, heatOf, HEAT_FULL_MS, balanceOf, agoWords, runDuration, stepLine, stepAside, usageLimit, limitHold, clockWords, escapeHtml };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
