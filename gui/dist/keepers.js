// Pure model of the ◉ Keepers view: a keeper's state from its session row,
// its wakes and calls as lines, and the editor's wake drafts. No DOM here:
// app.js renders it, gui/tests/keepers.test.js exercises it. The rules are
// the backend's (`application::keeper`); the contract is docs/keepers.md.
(function () {
  /// Mirrors `SignalKind` / `signal_label` in src/application/keeper.rs (a
  /// test reads that file to keep the two in step).
  const KEEPER_SIGNALS = [
    { id: "handback", label: "an agent hands an item back" },
    { id: "ci-failing", label: "a PR's checks fail" },
    { id: "new-threads", label: "a PR gets unanswered threads" },
    { id: "new-decisions", label: "an item gets open decisions" },
    { id: "session-errored", label: "a session errors" },
  ];

  const KEEPER_PERMISSIONS = [
    { id: "ask", label: "Ask before using tools" },
    { id: "edits", label: "Accept file edits" },
    { id: "plan", label: "Read-only (plan mode)" },
  ];

  const KEEPER_DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
  const WEEKDAYS = KEEPER_DAYS.slice(0, 5);

  /// Where a keeper stands. `row` is its session row, if the list has one.
  function keeperState(view, row, enabled) {
    const pending = (view.calls || []).some((c) => c.state === "pending");
    if (!enabled) return { id: "off", label: "keepers are off", cls: "" };
    if (view.keeper.paused) return { id: "paused", label: "paused", cls: "wf-changes" };
    if (!row || !row.is_running)
      return pending
        ? { id: "waking", label: "waking up", cls: "wf-active" }
        : { id: "asleep", label: "asleep", cls: "" };
    if (row.status === "Prompting") return { id: "blocked", label: "waiting for you", cls: "wf-changes" };
    if (row.status === "Waiting")
      return pending
        ? { id: "due", label: "call due", cls: "wf-active" }
        : { id: "idle", label: "awake, idle", cls: "wf-done" };
    return { id: "working", label: "working", cls: "wf-review" };
  }

  /// The keeper's session row: the running one first, else any.
  function keeperRow(sessions, id) {
    const mine = (sessions || []).filter((s) => s.keeper === id);
    return mine.find((s) => s.is_running) || mine[0] || null;
  }

  function ago(ms, now) {
    if (!ms) return "";
    const s = Math.max(0, Math.round((now - ms) / 1000));
    if (s < 60) return "just now";
    if (s < 3600) return `${Math.floor(s / 60)} min ago`;
    if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
    return `${Math.floor(s / 86400)} d ago`;
  }

  const CALL_STATES = {
    pending: { glyph: "⧖", label: "waiting to be delivered" },
    sent: { glyph: "✓", label: "delivered" },
    skipped: { glyph: "⊘", label: "skipped" },
    missed: { glyph: "◌", label: "missed" },
  };

  const SOURCES = { schedule: "scheduled", signal: "signal", you: "you" };

  /// One line of a keeper's call history.
  function callLine(call, now) {
    const st = CALL_STATES[call.state] || CALL_STATES.pending;
    const what = call.reason || (call.text || "").split("\n")[0] || "call";
    return {
      glyph: st.glyph,
      state: call.state,
      text: `${SOURCES[call.source] || call.source || "call"} · ${what}`,
      when: ago(call.sentAt || call.at, now),
      note: call.note || "",
      title: [st.label, call.note, call.text].filter(Boolean).join("\n\n"),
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
      agent: k.agent || "claude",
      cwd: k.cwd,
      home: view.home,
      paused: !!k.paused,
      state: keeperState(view, row, !!settings.enabled),
      rowId: row ? row.id : "",
      today: `${view.callsToday || 0}/${limit} calls today`,
      wakes: (k.wakes || []).map((w, i) => ({
        id: w.id,
        text: (view.wakes || [])[i] || "",
        next: (view.next || {})[w.id] || "",
        enabled: w.enabled !== false,
      })),
      calls: (view.calls || []).map((c) => ({ id: c.id, ...callLine(c, now) })),
      pending: (view.calls || []).filter((c) => c.state === "pending").length,
    };
  }

  /// A wake as the editor's form holds it.
  function wakeDraft(w) {
    const on = (w && w.on) || { kind: "daily", at: "09:00", days: WEEKDAYS };
    return {
      id: (w && w.id) || "",
      kind: on.kind === "every" || on.kind === "signal" ? on.kind : "daily",
      minutes: on.kind === "every" ? on.minutes : 60,
      at: on.kind === "daily" ? on.at : "09:00",
      days: on.kind === "daily" ? (on.days && on.days.length ? [...on.days] : [...KEEPER_DAYS]) : [...WEEKDAYS],
      signal: on.kind === "signal" ? on.signal : "handback",
      project: on.kind === "signal" ? on.project || "" : "",
      prompt: (w && w.prompt) || "",
      enabled: !w || w.enabled !== false,
    };
  }

  /// A draft back into the wake the backend stores, or `{ error }`.
  function wakeFromDraft(d) {
    let on;
    if (d.kind === "every") {
      const minutes = Number(d.minutes);
      if (!Number.isInteger(minutes) || minutes < 5 || minutes > 1440)
        return { error: "An interval is 5 to 1440 minutes" };
      on = { kind: "every", minutes };
    } else if (d.kind === "signal") {
      if (!KEEPER_SIGNALS.some((s) => s.id === d.signal)) return { error: "Pick a signal" };
      on = { kind: "signal", signal: d.signal, project: (d.project || "").trim() };
    } else {
      if (!/^([01]?\d|2[0-3]):[0-5]\d$/.test((d.at || "").trim())) return { error: "A time is HH:MM" };
      const days = KEEPER_DAYS.filter((x) => (d.days || []).includes(x));
      if (!days.length) return { error: "Pick at least one day" };
      on = { kind: "daily", at: d.at.trim(), days: days.length === 7 ? [] : days };
    }
    if (on.kind !== "signal" && !(d.prompt || "").trim())
      return { error: "Say what the keeper does when this wakes it" };
    return { wake: { id: d.id || "", on, prompt: (d.prompt || "").trim(), enabled: d.enabled !== false } };
  }

  /// Keeper sessions the sidebar lists under KEEPERS: those no workspace
  /// owns (an owned one stays with its workspace like any session).
  function sidebarKeeperRows(sessions, owned) {
    return (sessions || []).filter((s) => s.keeper && !owned(s.id));
  }

  /// Starting points for "New keeper…": a charter is written from the name,
  /// the wakes from here; everything stays editable.
  const KEEPER_TEMPLATES = [
    { id: "blank", name: "", label: "Blank", detail: "No wakes — call it yourself.", permission: "ask", wakes: [] },
    {
      id: "morning",
      name: "Morning brief",
      label: "Morning brief",
      detail: "Weekdays at 09:00: what needs you today.",
      permission: "plan",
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
      name: "CI watcher",
      label: "CI watcher",
      detail: "When a workflow PR's checks fail: find the cause, propose a fix.",
      permission: "plan",
      wakes: [
        {
          on: { kind: "signal", signal: "ci-failing", project: "" },
          prompt:
            "A pull request's checks started failing. Find out why from its CI output and the change, and say what fix you would make. Do not push anything.",
        },
      ],
    },
    {
      id: "handback",
      name: "Hand-back reader",
      label: "Hand-back reader",
      detail: "When an agent hands an item back: what to check before deciding.",
      permission: "plan",
      wakes: [
        {
          on: { kind: "signal", signal: "handback", project: "" },
          prompt:
            "An agent handed this workflow item back for a decision. Read its hand-off and latest review, and list what I should check before I decide.",
        },
      ],
    },
  ];

  const api = {
    KEEPER_TEMPLATES,
    KEEPER_SIGNALS,
    KEEPER_PERMISSIONS,
    KEEPER_DAYS,
    keeperState,
    keeperRow,
    keeperCard,
    callLine,
    wakeDraft,
    wakeFromDraft,
    sidebarKeeperRows,
  };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
