// Insights › Usage: the figures of `insights_usage` as the page shows them
// (docs/insights.md → Usage). Pure: no DOM, no IPC. The wiring is the
// *Usage* section of app/insights.js.
(function () {
  const PERIODS = [7, 14, 30, 60, 90];
  const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

  const num = (v) => (Number.isFinite(Number(v)) ? Number(v) : 0);
  const plural = (n, word) => `${n.toLocaleString("en-US")} ${word}${n === 1 ? "" : "s"}`;

  /// Dollars: cents under $100, whole dollars above.
  function usageMoney(v) {
    const n = num(v);
    if (n > 0 && n < 0.01) return "under $0.01";
    return n >= 100 ? `$${Math.round(n).toLocaleString("en-US")}` : `$${n.toFixed(2)}`;
  }

  /// A count of tokens or calls: 950, 12.4K, 3.1M, 1.25B.
  function usageCount(v) {
    const n = num(v);
    if (n < 1000) return String(Math.round(n));
    if (n < 1e6) return `${(n / 1e3).toFixed(1)}K`;
    if (n < 1e9) return `${(n / 1e6).toFixed(1)}M`;
    return `${(n / 1e9).toFixed(2)}B`;
  }

  function usageDuration(ms) {
    const min = Math.floor(num(ms) / 60000);
    if (min <= 0) return num(ms) > 0 ? "under a minute" : "0 min";
    if (min < 60) return `${min} min`;
    return `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")} min`;
  }

  const percent = (share) => {
    const p = num(share) * 100;
    return p > 0 && p < 1 ? "<1%" : `${Math.round(p)}%`;
  };

  /// The periods the picker offers, with the one in use among them.
  function usagePeriods(current) {
    const days = Math.round(num(current));
    const all = days > 0 && !PERIODS.includes(days) ? [...PERIODS, days].sort((a, b) => a - b) : PERIODS;
    return all.map((d) => ({ days: d, label: `${d} days`, on: d === days }));
  }

  /// What bars and shares measure: cost, or tokens when nothing is priced.
  function usageMeasure(report) {
    return num(report && report.totals && report.totals.cost) > 0 ? "cost" : "tokens";
  }

  function tokensOf(t) {
    return num(t && t.input) + num(t && t.output) + num(t && t.cacheRead) + num(t && t.cacheWrite);
  }

  /// The headline figures: one tile each, a value and what qualifies it.
  function usageTiles(report) {
    const t = (report && report.totals) || {};
    const cost = num(t.cost);
    const sub = num(t.subagentCost);
    const tiles = [
      { id: "sessions", label: "Sessions", value: num(t.sessions).toLocaleString("en-US"), hint: `on ${plural(num(t.activeDays), "day")}` },
      { id: "prompts", label: "Prompts", value: num(t.prompts).toLocaleString("en-US"), hint: num(t.sessions) ? `${(num(t.prompts) / num(t.sessions)).toFixed(1)} a session` : "" },
      { id: "time", label: "Working time", value: usageDuration(t.activeMs), hint: num(t.activeDays) ? `${usageDuration(num(t.activeMs) / num(t.activeDays))} a working day` : "" },
      { id: "tokens", label: "Tokens", value: usageCount(tokensOf(t.tokens)), hint: `${plural(num(t.requests), "request")} · ${percent(t.cacheHit)} read from cache` },
      {
        id: "cost",
        label: "Cost at list prices",
        value: usageMoney(cost),
        hint: cost > 0 && sub > 0 ? `${usageMoney(sub)} (${percent(sub / cost)}) by subagents` : "",
        title: "What these tokens cost at each model's public API price. A subscription is billed its flat fee instead.",
      },
    ];
    const bill = usageBilling(report);
    if (bill) tiles.push({ id: "billing", label: "Paid through", value: bill.value, hint: bill.hint, title: bill.title });
    return tiles;
  }

  /// Subscription against API keys, as one figure and its remainder.
  function usageBilling(report) {
    const rows = (report && report.byBilling) || [];
    if (!rows.length) return null;
    const measure = usageMeasure(report);
    const of = (key) => rows.find((r) => r.key === key);
    const amount = (r) => (r ? (measure === "cost" ? num(r.cost) : num(r.tokens)) : 0);
    const total = rows.reduce((sum, r) => sum + amount(r), 0);
    if (!total) return null;
    const top = [...rows].sort((a, b) => amount(b) - amount(a))[0];
    const api = of("api");
    const rest = rows.filter((r) => r !== top && amount(r) > 0).map((r) => `${r.label} ${percent(amount(r) / total)}`);
    return {
      value: percent(amount(top) / total),
      hint: [top.label, api && api !== top && measure === "cost" ? `${usageMoney(api.cost)} billed to API keys` : "", ...rest.filter((x) => !api || api === top || !x.startsWith(api.label))].filter(Boolean).join(" · "),
      title: "Subscription: the agent was signed in to a plan. API: an API key, billed per token. Not recorded: the transcript does not say.",
    };
  }

  /// Per-session spread: one row per measure, lowest to highest.
  function usageSpread(report) {
    const p = (report && report.perSession) || {};
    const row = (id, label, d, fmt) => {
      const v = d || {};
      return { id, label, min: fmt(v.min), median: fmt(v.median), avg: fmt(v.avg), p90: fmt(v.p90), max: fmt(v.max) };
    };
    return [
      row("cost", "Cost", p.cost, usageMoney),
      row("tokens", "Tokens", p.tokens, usageCount),
      row("time", "Working time", p.activeMs, usageDuration),
      row("prompts", "Prompts", p.prompts, (v) => String(Math.round(num(v) * 10) / 10)),
    ];
  }

  const TABLES = [
    { id: "agent", key: "byAgent", title: "By agent CLI", hint: "which harness ran the sessions" },
    { id: "provider", key: "byProvider", title: "By provider", hint: "who served the models" },
    { id: "billing", key: "byBilling", title: "Subscription or API", hint: "how the tokens were paid for" },
    { id: "model", key: "byModel", title: "By model", hint: "" },
    { id: "project", key: "byProject", title: "By project", hint: "worktrees count with their repository" },
    { id: "kind", key: "byKind", title: "By kind of work", hint: "who started the session" },
    { id: "job", key: "byJob", title: "Workflow rounds by job", hint: "" },
    { id: "item", key: "byItem", title: "By workflow item", hint: "what each feature cost, every round added up" },
    { id: "workspace", key: "byWorkspace", title: "By workspace", hint: "the sessions each workspace holds today" },
  ];

  /// One breakdown row: its bar (share of the table's largest) and its facts.
  function tableRow(r, measure, top) {
    const amount = measure === "cost" ? num(r.cost) : num(r.tokens);
    const facts = [plural(num(r.sessions), "session"), `${usageCount(r.tokens)} tokens`];
    if (num(r.activeMs) > 0) facts.push(usageDuration(r.activeMs));
    return {
      key: r.key,
      label: r.label || r.key,
      value: measure === "cost" ? usageMoney(r.cost) : usageCount(r.tokens),
      share: percent(r.share),
      bar: top > 0 ? Math.max(amount / top, amount > 0 ? 0.01 : 0) : 0,
      facts: facts.join(" · "),
    };
  }

  /// The breakdowns that have rows, each sorted as the backend ranked it.
  function usageTables(report) {
    const measure = usageMeasure(report);
    const out = [];
    for (const t of TABLES) {
      const rows = (report && report[t.key]) || [];
      if (!rows.length) continue;
      const top = Math.max(...rows.map((r) => (measure === "cost" ? num(r.cost) : num(r.tokens))));
      out.push({ id: t.id, title: t.title, hint: t.hint, rows: rows.map((r) => tableRow(r, measure, top)) });
    }
    return out;
  }

  /// Tools by calls, with a bar against the most used.
  function usageTools(report) {
    const tools = (report && report.tools) || [];
    const top = Math.max(0, ...tools.map((t) => num(t.count)));
    return tools.map((t) => ({ label: t.name, value: num(t.count).toLocaleString("en-US"), bar: top ? num(t.count) / top : 0 }));
  }

  /// The window day by day: a column per day, scaled to the highest.
  function usageDays(report) {
    const days = (report && report.days) || [];
    const measure = usageMeasure(report);
    const amount = (d) => (measure === "cost" ? num(d.cost) : num(d.tokens));
    const max = Math.max(0, ...days.map(amount));
    const fmt = measure === "cost" ? usageMoney : usageCount;
    const step = Math.max(1, Math.ceil(days.length / 10));
    return {
      measure,
      max: fmt(max),
      bars: days.map((d, i) => {
        const date = new Date(`${d.date}T12:00:00`);
        const day = Number.isNaN(date.getTime()) ? d.date : date.toLocaleDateString("en-US", { weekday: "short", day: "numeric", month: "short" });
        return {
          date: d.date,
          height: max ? amount(d) / max : 0,
          tick: i % step === 0 || i === days.length - 1 ? String(d.date).slice(5) : "",
          title: num(d.sessions)
            ? `${day}: ${fmt(amount(d))} · ${plural(num(d.sessions), "session")} · ${usageDuration(d.activeMs)}`
            : `${day}: nothing`,
        };
      }),
    };
  }

  /// When you work: columns by hour of day and by weekday, on working time
  /// (cost when no time was recorded).
  function usageRhythm(report) {
    const build = (slots, label) => {
      const list = slots || [];
      const timed = list.some((s) => num(s.activeMs) > 0);
      const amount = (s) => (timed ? num(s.activeMs) : num(s.cost));
      const max = Math.max(0, ...list.map(amount));
      return list.map((s, i) => ({
        tick: label(i),
        height: max ? amount(s) / max : 0,
        title: `${label(i, true)}: ${usageDuration(s.activeMs)} · ${usageMoney(s.cost)}`,
      }));
    };
    const hours = build(report && report.hours, (i, long) => (long ? `${String(i).padStart(2, "0")}:00` : i % 3 === 0 ? String(i).padStart(2, "0") : ""));
    const weekdays = build(report && report.weekdays, (i) => WEEKDAYS[i] || "");
    const peak = (bars) => bars.reduce((best, b, i) => (b.height > (best ? best.height : 0) ? { ...b, i } : best), null);
    const h = peak(hours);
    const w = peak(weekdays);
    return {
      hours,
      weekdays,
      busiest: [h ? `${String(h.i).padStart(2, "0")}:00 is your busiest hour` : "", w ? `${WEEKDAYS[w.i]} your busiest day` : ""].filter(Boolean).join(", "),
    };
  }

  /// A session of the costliest / cheapest / longest lists.
  function sessionRow(r) {
    return {
      id: r.id,
      name: r.name || r.id,
      value: usageMoney(r.cost),
      facts: [r.project, r.kind, r.model, `${usageCount(r.tokens)} tokens`, usageDuration(r.activeMs), plural(num(r.prompts), "prompt")].filter(Boolean).join(" · "),
      when: r.last ? new Date(r.last).toLocaleDateString("en-US", { day: "numeric", month: "short" }) : "",
    };
  }

  function usageSessions(report) {
    const lists = [
      { id: "costliest", title: "Costliest sessions", rows: (report && report.costliest) || [] },
      { id: "cheapest", title: "Cheapest sessions", rows: (report && report.cheapest) || [] },
      { id: "longest", title: "Longest sessions", rows: (report && report.longest) || [] },
    ];
    return lists
      .filter((l) => l.rows.length)
      .map((l) => ({
        id: l.id,
        title: l.title,
        rows: l.rows.map((r) => (l.id === "longest" ? { ...sessionRow(r), value: usageDuration(r.activeMs) } : sessionRow(r))),
      }));
  }

  /// Models with no known price: their tokens are counted, their cost is not.
  function usageUnpriced(report) {
    const list = (report && report.unpriced) || [];
    if (!list.length) return "";
    return `Not in the cost: ${list.map((u) => `${u.model} (${usageCount(u.tokens)} tokens)`).join(", ")} — no list price is known for ${list.length === 1 ? "it" : "them"}.`;
  }

  /// The line under the title: the window read, or why there is nothing.
  function usageHeadline(report) {
    const w = report && report.window;
    if (!w) return "";
    const d = (s) => {
      const date = new Date(`${s}T12:00:00`);
      return Number.isNaN(date.getTime()) ? s : date.toLocaleDateString("en-US", { day: "numeric", month: "short" });
    };
    return `${d(w.from)} to ${d(w.to)}`;
  }

  const usageEmpty = (report) => !num(report && report.totals && report.totals.sessions);

  const api = {
    usageMoney,
    usageCount,
    usageDuration,
    usagePeriods,
    usageMeasure,
    usageTiles,
    usageBilling,
    usageSpread,
    usageTables,
    usageTools,
    usageDays,
    usageRhythm,
    usageSessions,
    usageUnpriced,
    usageHeadline,
    usageEmpty,
  };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
